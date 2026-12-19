use super::*;
use config::{Config, ConfigClient};
use soroban_sdk::testutils::Address as _;
use soroban_sdk::Env;

/// Register config and disputes without wiring any contract addresses.
fn setup_unwired() -> (Env, DisputesClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let usdc = Address::generate(&env);
    let treasury = Address::generate(&env);
    let cfg_id = env.register(Config, (&admin, &usdc, &treasury));
    // Intentionally do NOT wire group_buy or any other address
    let _ = ConfigClient::new(&env, &cfg_id);
    let disputes_id = env.register(Disputes, (&cfg_id,));
    (env.clone(), DisputesClient::new(&env, &disputes_id))
}

#[test]
fn disputes_rejects_open_when_group_buy_address_unset() {
    let (env, disputes) = setup_unwired();
    let opener = Address::generate(&env);
    let evidence = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
    // open() calls gb() which calls cfg.get_address("group_buy") — not set
    let result = disputes.try_open(
        &opener,
        &1u64,
        &sp_common::types::DisputeReason::Other,
        &1u32,
        &evidence,
    );
    assert!(
        result.is_err(),
        "expected error when group_buy address is unset"
    );
}


struct Ctx {
    env: Env,
    dis: DisputesClient<'static>,
    cfg: ConfigClient<'static>,
}

fn setup() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    env.ledger().set_timestamp(1_000);
    let admin = Address::generate(&env);
    let usdc = Address::generate(&env);
    let treasury = Address::generate(&env);
    let cfg_id = env.register(Config, (&admin, &usdc, &treasury));
    let cfg = ConfigClient::new(&env, &cfg_id);

    // Wire up stub addresses for the contracts disputes depends on
    cfg.set_address(&keys::GROUP_BUY, &Address::generate(&env));
    cfg.set_address(&keys::REPUTATION, &Address::generate(&env));

    let dis_id = env.register(Disputes, (&cfg_id,));
    // Tell config where disputes lives (group_buy freeze check needs it)
    cfg.set_address(&keys::DISPUTES, &dis_id);

    Ctx {
        dis: DisputesClient::new(&env, &dis_id),
        cfg,
        env,
    }
}

// Issue #322: resolve is restricted to arbiters listed in config.
//
// Acceptance criteria tested here:
//   - Non-arbiter fails (NotArbiter error fires before any dispute/pool lookup)
//   - Removed arbiter fails (same code path after set_arbiter(addr, false))
//
// "Arbiter succeeds" requires a Delivered pool+dispute and is covered by integration tests.

#[test]
fn non_arbiter_cannot_resolve() {
    let c = setup();
    let stranger = Address::generate(&c.env);
    let h = BytesN::from_array(&c.env, &[1u8; 32]);
    // The NotArbiter check fires before the dispute is loaded, so dispute_id 0 is fine here.
    assert!(c
        .dis
        .try_resolve(&stranger, &0, &Outcome::RefundPool, &h)
        .is_err());
}

#[test]
fn removed_arbiter_cannot_resolve() {
    let c = setup();
    let arbiter = Address::generate(&c.env);
    c.cfg.set_arbiter(&arbiter, &true);
    assert!(c.cfg.is_arbiter(&arbiter));

    // Remove the arbiter
    c.cfg.set_arbiter(&arbiter, &false);
    assert!(!c.cfg.is_arbiter(&arbiter));

    let h = BytesN::from_array(&c.env, &[2u8; 32]);
    // After removal the same NotArbiter path is taken.
    assert!(c
        .dis
        .try_resolve(&arbiter, &0, &Outcome::RefundPool, &h)
        .is_err());
}

// Issue #321: add_evidence is limited to dispute parties and the arbiter.
//
// Acceptance criteria tested here:
//   - Calling add_evidence on a nonexistent dispute returns NotFound,
//     which is the first barrier any outsider hits.
//
// Full role-matrix tests (outsider vs parties vs arbiter on a live dispute)
// require a Delivered pool and a mock USDC token; those are covered by
// integration tests that set up the complete lifecycle.

#[test]
fn add_evidence_on_missing_dispute_returns_not_found() {
    let c = setup();
    let caller = Address::generate(&c.env);
    let h = BytesN::from_array(&c.env, &[3u8; 32]);
    // dispute id 99 does not exist → NotFound
    let err = c.dis.try_add_evidence(&caller, &99, &h);
    assert!(err.is_err());
}

#[test]
fn open_disputes_of_empty_pool_returns_empty() {
    let c = setup();
    let result = c.dis.open_disputes_of(&999);
    assert_eq!(result.len(), 0);
}

mod pagination_and_counts {
    extern crate std;
    use crate::*;
    use soroban_sdk::{vec, Address, Env};

    /// Seed a PoolList directly into storage and return a DisputesClient backed by it.
    fn setup_list(env: &Env, pool_id: u64, ids: &[u64]) -> DisputesClient<'_> {
        use soroban_sdk::testutils::Address as _;
        // Register the contract with a dummy config address (we seed storage manually).
        let dummy_config = Address::generate(env);
        let id = env.register(Disputes, (dummy_config,));
        let client = DisputesClient::new(env, &id);
        env.as_contract(&id, || {
            let mut v = Vec::new(env);
            for &x in ids {
                v.push_back(x);
            }
            env.storage()
                .persistent()
                .set(&Key::PoolList(pool_id), &v);
        });
        client
    }

    #[test]
    fn page_size_zero_returns_empty() {
        let env = Env::default();
        let c = setup_list(&env, 1, &[10, 20, 30]);
        let page = c.open_disputes_of_page(&1, &0, &0);
        assert_eq!(page.len(), 0);
    }

    #[test]
    fn page_size_one_returns_single_item() {
        let env = Env::default();
        let c = setup_list(&env, 1, &[10, 20, 30]);
        let page = c.open_disputes_of_page(&1, &0, &1);
        assert_eq!(page, vec![&env, 10u64]);
        let page2 = c.open_disputes_of_page(&1, &1, &1);
        assert_eq!(page2, vec![&env, 20u64]);
    }

    #[test]
    fn large_limit_clamped_to_list_length() {
        let env = Env::default();
        let ids: std::vec::Vec<u64> = (1..=5).collect();
        let c = setup_list(&env, 1, &ids);
        // limit far exceeds the 5-item list; expect all 5 items back.
        let page = c.open_disputes_of_page(&1, &0, &1_000_000);
        assert_eq!(page.len(), 5);
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(page.get(i as u32), Some(*id));
        }
    }

    #[test]
    fn pages_stitched_together_equal_full_list() {
        let env = Env::default();
        let ids: std::vec::Vec<u64> = (1..=7).collect();
        let c = setup_list(&env, 2, &ids);
        let full = c.open_disputes_of(&2);

        // Collect two pages of 4 and stitch them.
        let p0 = c.open_disputes_of_page(&2, &0, &4);
        let p1 = c.open_disputes_of_page(&2, &4, &4);
        let mut stitched = Vec::new(&env);
        for x in p0.iter() {
            stitched.push_back(x);
        }
        for x in p1.iter() {
            stitched.push_back(x);
        }
        assert_eq!(stitched, full);
    }

    #[test]
    fn start_beyond_list_returns_empty() {
        let env = Env::default();
        let c = setup_list(&env, 3, &[1, 2, 3]);
        let page = c.open_disputes_of_page(&3, &10, &5);
        assert_eq!(page.len(), 0);
    }

    #[test]
    fn dispute_count_of_starts_at_zero_and_updates() {
        use soroban_sdk::testutils::Address as _;
        let env = Env::default();
        let pool_id: u64 = 99;
        let dummy_config = Address::generate(&env);
        let id = env.register(Disputes, (dummy_config,));
        let client = DisputesClient::new(&env, &id);

        // Seed zero counts explicitly.
        let counts = client.dispute_count_of(&pool_id);
        assert_eq!(counts.open, 0);
        assert_eq!(counts.total, 0);

        // Seed two open disputes.
        env.as_contract(&id, || {
            inc_pool_count(&env, pool_id);
            inc_pool_count(&env, pool_id);
        });
        let counts = client.dispute_count_of(&pool_id);
        assert_eq!(counts.open, 2);
        assert_eq!(counts.total, 2);

        // Resolve one (decrement open, total stays).
        env.as_contract(&id, || {
            dec_pool_open_count(&env, pool_id);
        });
        let counts = client.dispute_count_of(&pool_id);
        assert_eq!(counts.open, 1);
        assert_eq!(counts.total, 2);
    }
}
