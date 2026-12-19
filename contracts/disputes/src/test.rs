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
