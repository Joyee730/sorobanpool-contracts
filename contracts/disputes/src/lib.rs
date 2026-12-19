#![no_std]
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, panic_with_error, symbol_short, token,
    Address, BytesN, Env, Symbol, Vec,
};
use sp_common::clients::{ConfigClient, GroupBuyClient, ReputationClient};
use sp_common::events::{self, emit};
use sp_common::keys;
use sp_common::math::{bp_of, round_supplier_payable};
use sp_common::ttl::bump_persistent;
use sp_common::types::{Dispute, DisputeReason, Outcome, Role};

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    NotInitialised = 400,
    NotAParty = 401,
    BadClaim = 402,
    NotFound = 403,
    AlreadyResolved = 404,
    NotArbiter = 405,
    ArbiterConflict = 406,
    SlaPassed = 407,
    SlaNotReached = 408,
    BadOutcome = 409,
    TooMuchEvidence = 410,
    Overflow = 411,
    AlreadyDisputed = 412,
    TooManyOpenDisputes = 413,
    EvidenceClosed = 414,
}

#[contracttype]
#[derive(Clone)]
enum Key {
    Config,
    NextId,
    Dispute(u64),
    PoolList(u64),
    /// Set once a party has opened a dispute on a pool; never cleared (see `open`).
    Opened(u64, Address),
    /// Running `(open, total)` counts for a pool; bumped on `open` and decremented on `resolve`/`timeout`.
    PoolCount(u64),
}

/// Open and total (open + resolved) dispute counts for a pool.
#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisputeCounts {
    pub open: u32,
    pub total: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Member,
    Organizer,
    Supplier,
}

const C: Symbol = symbol_short!("disputes");
const MAX_EVIDENCE: u32 = 20;
/// Cap on disputes open at once for one pool. A party may open only one dispute per pool and a pool has at
/// most 200 members, so the absolute ceiling is 202; this lower, explicit cap also bounds the size of
/// `open_disputes_of` and matches the 50-item batch size used for member pages and refund pushes.
const MAX_OPEN_DISPUTES_PER_POOL: u32 = 50;

fn fail<T>(env: &Env, e: Error) -> T {
    panic_with_error!(env, e)
}
fn cfg(env: &Env) -> ConfigClient<'_> {
    let a: Address = env
        .storage()
        .instance()
        .get(&Key::Config)
        .unwrap_or_else(|| fail(env, Error::NotInitialised));
    ConfigClient::new(env, &a)
}
fn gb(env: &Env) -> GroupBuyClient<'_> {
    GroupBuyClient::new(env, &cfg(env).get_address(&keys::GROUP_BUY))
}
fn me(env: &Env) -> Address {
    env.current_contract_address()
}
fn ck<T>(env: &Env, v: Option<T>) -> T {
    v.unwrap_or_else(|| fail(env, Error::Overflow))
}
fn load(env: &Env, id: u64) -> Dispute {
    let k = Key::Dispute(id);
    let d: Dispute = env
        .storage()
        .persistent()
        .get(&k)
        .unwrap_or_else(|| fail(env, Error::NotFound));
    bump_persistent(env, &k);
    d
}
fn save(env: &Env, d: &Dispute) {
    let k = Key::Dispute(d.id);
    env.storage().persistent().set(&k, d);
    bump_persistent(env, &k);
}
fn rep(env: &Env, subject: &Address, role: Role, ev: Symbol) {
    let r = ReputationClient::new(env, &cfg(env).get_address(&keys::REPUTATION));
    r.record(&me(env), subject, &role, &ev);
}
fn role_of(side: Side) -> Role {
    match side {
        Side::Member => Role::Trader,
        Side::Organizer => Role::Organizer,
        Side::Supplier => Role::Supplier,
    }
}

fn side_of(env: &Env, pool_id: u64, who: &Address) -> Option<Side> {
    let g = gb(env);
    let pool = g.pool(&pool_id);
    if *who == pool.terms.supplier {
        Some(Side::Supplier)
    } else if *who == pool.organizer {
        Some(Side::Organizer)
    } else if g
        .commitment(&pool_id, who)
        .map(|c| c.units > 0)
        .unwrap_or(false)
    {
        Some(Side::Member)
    } else {
        None
    }
}

fn inc_pool_count(env: &Env, pool_id: u64) {
    let k = Key::PoolCount(pool_id);
    let mut c: DisputeCounts = env
        .storage()
        .persistent()
        .get(&k)
        .unwrap_or(DisputeCounts { open: 0, total: 0 });
    c.open = c.open.saturating_add(1);
    c.total = c.total.saturating_add(1);
    env.storage().persistent().set(&k, &c);
    bump_persistent(env, &k);
}

fn dec_pool_open_count(env: &Env, pool_id: u64) {
    let k = Key::PoolCount(pool_id);
    let mut c: DisputeCounts = env
        .storage()
        .persistent()
        .get(&k)
        .unwrap_or(DisputeCounts { open: 0, total: 0 });
    c.open = c.open.saturating_sub(1);
    env.storage().persistent().set(&k, &c);
    bump_persistent(env, &k);
}

fn remove_from_pool_list(env: &Env, pool_id: u64, id: u64) {
    let k = Key::PoolList(pool_id);
    let list: Vec<u64> = env
        .storage()
        .persistent()
        .get(&k)
        .unwrap_or_else(|| Vec::new(env));
    let mut out = Vec::new(env);
    for x in list.iter() {
        if x != id {
            out.push_back(x);
        }
    }
    env.storage().persistent().set(&k, &out);
}

/// Pays out a deposit and applies the money outcome to `group_buy`.
fn finish(
    env: &Env,
    d: &mut Dispute,
    side: Side,
    outcome: Outcome,
    to_member: i128,
    to_supplier: i128,
    deposit_back: bool,
) {
    let g = gb(env);
    let pool = g.pool(&d.pool_id);
    let target = if side == Side::Member {
        Some(d.opener.clone())
    } else {
        None
    };
    g.apply_outcome(&me(env), &d.pool_id, &target, &to_member, &to_supplier);
    d.resolved = true;
    d.outcome = Vec::from_array(env, [outcome]);
    save(env, d);
    remove_from_pool_list(env, d.pool_id, d.id);
    dec_pool_open_count(env, d.pool_id);
    let usdc = token::Client::new(env, &cfg(env).usdc());
    if d.deposit > 0 {
        let to = if deposit_back {
            d.opener.clone()
        } else if side == Side::Supplier {
            pool.organizer.clone()
        } else {
            pool.terms.supplier.clone()
        };
        usdc.transfer(&me(env), &to, &d.deposit);
    }
    let opener_won = deposit_back;
    if side != Side::Supplier && !opener_won {
        rep(env, &d.opener, role_of(side), symbol_short!("d_lost"));
    } else if opener_won {
        rep(env, &d.opener, role_of(side), symbol_short!("d_won"));
    } else {
        rep(env, &d.opener, role_of(side), symbol_short!("d_lost"));
    }
    // The supplier loses when the group side takes at least half of the claim.
    if side != Side::Supplier && to_member > 0 && to_member * 2 >= d.claimed_amount {
        rep(
            env,
            &pool.terms.supplier,
            Role::Supplier,
            symbol_short!("d_lost"),
        );
    }
}

#[contract]
pub struct Disputes;

#[contractimpl]
impl Disputes {
    pub fn __constructor(env: Env, config: Address) {
        env.storage().instance().set(&Key::Config, &config);
        env.storage().instance().set(&Key::NextId, &1u64);
    }

    pub fn open(
        env: Env,
        opener: Address,
        pool_id: u64,
        reason: DisputeReason,
        claimed_units: u32,
        evidence: BytesN<32>,
    ) -> u64 {
        opener.require_auth();
        let g = gb(&env);
        let pool = g.pool(&pool_id);
        let side = side_of(&env, pool_id, &opener).unwrap_or_else(|| fail(&env, Error::NotAParty));
        let limit = match side {
            Side::Member => g.allocated_units_of(&pool_id, &opener),
            Side::Organizer => pool.received_units,
            Side::Supplier => pool.total_units,
        };
        if claimed_units == 0 || claimed_units > limit {
            fail::<()>(&env, Error::BadClaim);
        }
        // One dispute per party per pool, open or resolved. Without this a member could re-claim the same units
        // in many disputes, each freezing (and on RefundMember or SLA timeout, paying out) more of the supplier's
        // payable than their allocation. It also bounds the pool's dispute list to members + organizer + supplier.
        let ok = Key::Opened(pool_id, opener.clone());
        if env.storage().persistent().has(&ok) {
            fail::<()>(&env, Error::AlreadyDisputed);
        }
        let lk = Key::PoolList(pool_id);
        let mut list: Vec<u64> = env
            .storage()
            .persistent()
            .get(&lk)
            .unwrap_or_else(|| Vec::new(&env));
        if list.len() >= MAX_OPEN_DISPUTES_PER_POOL {
            fail::<()>(&env, Error::TooManyOpenDisputes);
        }
        env.storage().persistent().set(&ok, &true);
        bump_persistent(&env, &ok);
        let claimed_amount = ck(&env, (claimed_units as i128).checked_mul(pool.final_price));
        let params = cfg(&env).get_params();
        let pct = ck(&env, bp_of(claimed_amount, params.dispute_deposit_bp));
        let deposit = pct.max(params.dispute_deposit_min).min(claimed_amount);

        let id: u64 = env.storage().instance().get(&Key::NextId).unwrap_or(1);
        env.storage().instance().set(&Key::NextId, &(id + 1));

        // Freezes first: group_buy rejects if the window is closed or the amount is too large.
        g.freeze(&me(&env), &pool_id, &claimed_amount);
        if deposit > 0 {
            token::Client::new(&env, &cfg(&env).usdc()).transfer(&opener, me(&env), &deposit);
        }
        let d = Dispute {
            id,
            pool_id,
            opener: opener.clone(),
            reason,
            claimed_units,
            claimed_amount,
            deposit,
            evidence: Vec::from_array(&env, [evidence]),
            opened_at: env.ledger().timestamp(),
            resolved: false,
            outcome: Vec::new(&env),
        };
        save(&env, &d);
        list.push_back(id);
        env.storage().persistent().set(&lk, &list);
        bump_persistent(&env, &lk);
        inc_pool_count(&env, pool_id);
        rep(&env, &opener, role_of(side), symbol_short!("d_open"));
        emit(
            &env,
            C,
            events::D_OPEN,
            id,
            (pool_id, opener, claimed_amount),
        );
        id
    }

    pub fn add_evidence(env: Env, party: Address, dispute_id: u64, evidence: BytesN<32>) {
        party.require_auth();
        let mut d = load(&env, dispute_id);
        if d.resolved {
            fail::<()>(&env, Error::EvidenceClosed);
        }
        if side_of(&env, d.pool_id, &party).is_none()
            || (party != d.opener && {
                let pool = gb(&env).pool(&d.pool_id);
                party != pool.terms.supplier && party != pool.organizer
            })
        {
            fail::<()>(&env, Error::NotAParty);
        }
        if d.evidence.len() >= MAX_EVIDENCE {
            fail::<()>(&env, Error::TooMuchEvidence);
        }
        d.evidence.push_back(evidence.clone());
        save(&env, &d);
        emit(&env, C, events::D_EVID, dispute_id, (party, evidence));
    }

    pub fn resolve(
        env: Env,
        arbiter: Address,
        dispute_id: u64,
        outcome: Outcome,
        reasoning_hash: BytesN<32>,
    ) {
        arbiter.require_auth();
        let c = cfg(&env);
        if !c.is_arbiter(&arbiter) {
            fail::<()>(&env, Error::NotArbiter);
        }
        let mut d = load(&env, dispute_id);
        if d.resolved {
            fail::<()>(&env, Error::AlreadyResolved);
        }
        let params = c.get_params();
        if env.ledger().timestamp() > d.opened_at + params.arbitration_sla_secs {
            fail::<()>(&env, Error::SlaPassed);
        }
        // An arbiter cannot rule on a pool they organized, supplied or joined.
        if side_of(&env, d.pool_id, &arbiter).is_some() {
            fail::<()>(&env, Error::ArbiterConflict);
        }
        let side = side_of(&env, d.pool_id, &d.opener).unwrap_or(Side::Member);
        let a = d.claimed_amount;
        let (to_member, to_supplier, opener_won) = match outcome {
            Outcome::ReleaseToSupplier => (0, a, side == Side::Supplier),
            Outcome::RefundMember(units) => {
                let g = gb(&env);
                let pool = g.pool(&d.pool_id);
                let allocation = match side {
                    Side::Member => g.allocated_units_of(&d.pool_id, &d.opener),
                    Side::Organizer => pool.received_units,
                    Side::Supplier => pool.total_units,
                };
                if units > allocation || units > d.claimed_units {
                    fail::<()>(&env, Error::BadOutcome);
                }
                let m = ck(&env, (units as i128).checked_mul(pool.final_price));
                (m, a - m, side != Side::Supplier && units > 0)
            }
            Outcome::Split(bp) => {
                if bp > 10_000 {
                    fail::<()>(&env, Error::BadOutcome);
                }
                let to_supplier = ck(&env, round_supplier_payable(a, bp));
                (a - to_supplier, to_supplier, true)
            }
            Outcome::RefundPool => (a, 0, side != Side::Supplier),
        };
        finish(
            &env,
            &mut d,
            side,
            outcome,
            to_member,
            to_supplier,
            opener_won,
        );
        emit(
            &env,
            C,
            events::D_RESOLVE,
            dispute_id,
            (arbiter, reasoning_hash),
        );
    }

    /// Permissionless once the arbitration SLA has passed: the frozen amount goes to the disputer.
    pub fn timeout(env: Env, dispute_id: u64) {
        let mut d = load(&env, dispute_id);
        if d.resolved {
            fail::<()>(&env, Error::AlreadyResolved);
        }
        let params = cfg(&env).get_params();
        if env.ledger().timestamp() <= d.opened_at + params.arbitration_sla_secs {
            fail::<()>(&env, Error::SlaNotReached);
        }
        let side = side_of(&env, d.pool_id, &d.opener).unwrap_or(Side::Member);
        let a = d.claimed_amount;
        if side == Side::Supplier {
            finish(&env, &mut d, side, Outcome::ReleaseToSupplier, 0, a, true);
        } else {
            let units = d.claimed_units;
            finish(&env, &mut d, side, Outcome::RefundMember(units), a, 0, true);
        }
        emit(&env, C, events::D_TIMEOUT, dispute_id, true);
    }

    pub fn dispute_count_of(env: Env, pool_id: u64) -> DisputeCounts {
        env.storage()
            .persistent()
            .get(&Key::PoolCount(pool_id))
            .unwrap_or(DisputeCounts { open: 0, total: 0 })
    }

    pub fn dispute(env: Env, id: u64) -> Dispute {
        load(&env, id)
    }

    pub fn open_disputes_of(env: Env, pool_id: u64) -> Vec<u64> {
        env.storage()
            .persistent()
            .get(&Key::PoolList(pool_id))
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Paged form of `open_disputes_of`. Returns at most `limit` ids from `start` onwards; out-of-range
    /// pages are empty. The full view is kept for existing callers and is bounded by the per-pool cap.
    /// A `limit` of 0 returns an empty list; a `limit` larger than the remaining entries returns what
    /// is available (clamped by `min(list.len())`).
    pub fn open_disputes_of_page(env: Env, pool_id: u64, start: u32, limit: u32) -> Vec<u64> {
        let list: Vec<u64> = env
            .storage()
            .persistent()
            .get(&Key::PoolList(pool_id))
            .unwrap_or_else(|| Vec::new(&env));
        let mut out = Vec::new(&env);
        let end = start.saturating_add(limit).min(list.len());
        for i in start..end {
            if let Some(id) = list.get(i) {
                out.push_back(id);
            }
        }
        out
    }
}

#[cfg(test)]
mod test {
    extern crate std;
    use super::*;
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
