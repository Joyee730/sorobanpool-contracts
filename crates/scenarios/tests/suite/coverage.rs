//! Read paths and guard rails not exercised by the flow tests.
use scenarios::*;
use soroban_sdk::testutils::{Address as _, Events as _};
use soroban_sdk::{symbol_short, xdr, Address, Symbol};
use sp_common::events::ALL_EVENTS;
use sp_common::types::{DisputeReason, Outcome, PoolState, Role};
use std::collections::BTreeSet;

#[test]
fn views_report_consistent_figures() {
    let c = setup();
    let pool = c.pool(100);
    assert_eq!(c.gb.quote_commit(&pool, &10), 10 * USDC);
    let [a, b, cc, d] = c.fill_standard(pool);
    let listed = c.gb.members(&pool, &0, &10);
    assert_eq!(listed.len(), 4);
    assert_eq!(c.gb.members(&pool, &2, &1).len(), 1);
    assert_eq!(c.gb.members(&pool, &10, &5).len(), 0);
    assert!(
        listed.contains(&a) && listed.contains(&b) && listed.contains(&cc) && listed.contains(&d)
    );

    let (net, plat, org, refunds) = c.gb.payout_preview(&pool);
    let gross = 336 * USDC;
    assert_eq!(net + plat + org, gross);
    assert_eq!(refunds, 400 * USDC - gross);

    c.deliver(pool, 420);
    let (net2, plat2, org2, _) = c.gb.payout_preview(&pool);
    assert_eq!((net, plat, org), (net2, plat2, org2));
    assert!(c.gb.confirm_deadline(&pool) > c.now());
    assert_eq!(c.gb.refundable_of(&pool, &a), 0);
    assert_eq!(c.gb.refundable_of(&pool, &Address::generate(&c.env)), 0);
    for m in [&a, &b, &cc, &d] {
        c.gb.confirm_pickup(m, &pool);
    }
    c.gb.settle(&pool);
    assert_eq!(c.gb.refundable_of(&pool, &a), 12 * USDC);
    c.gb.claim_refund(&a, &pool);
    assert_eq!(c.gb.refundable_of(&pool, &a), 0);
}

#[test]
fn dispute_deadline_returns_window_end_for_delivered_pools() {
    let c = setup();
    let pool = c.pool(100);
    // Cannot call dispute_deadline before Delivered
    assert!(c.gb.try_dispute_deadline(&pool).is_err());

    let [a, b, cc, d] = c.fill_standard(pool);
    assert!(c.gb.try_dispute_deadline(&pool).is_err());

    // Now deliver - should work in Delivered state
    c.deliver(pool, 420);
    let p = c.gb.pool(&pool);
    let params = c.cfg.get_params();
    let expected_deadline = p.delivered_at + params.confirm_window_secs;
    assert_eq!(c.gb.dispute_deadline(&pool), expected_deadline);

    // Should also work in Settled state
    for m in [&a, &b, &cc, &d] {
        c.gb.confirm_pickup(m, &pool);
    }
    c.gb.settle(&pool);
    assert_eq!(c.gb.dispute_deadline(&pool), expected_deadline);
}

#[test]
fn dispute_deadline_respects_perishable_window() {
    let c = setup();
    // Create a perishable pool
    let mut terms = c.terms();
    terms.perishable = true;
    let pool = c.gb.create_pool(
        &c.organizer,
        &terms,
        &h(&c.env, 7),
        &0,
        &None,
        &(c.now() + DAY),
    );

    let _ = c.fill_standard(pool);
    c.deliver(pool, 420);

    let p = c.gb.pool(&pool);
    let params = c.cfg.get_params();
    let expected_deadline = p.delivered_at + params.perishable_confirm_window_secs;
    assert_eq!(c.gb.dispute_deadline(&pool), expected_deadline);
}

#[test]
fn payout_preview_before_close_uses_moq_floor() {
    let c = setup();
    let pool = c.pool(0);
    let t = c.trader();
    c.gb.commit(&t, &pool, &10);
    let (net, plat, org, refunds) = c.gb.payout_preview(&pool);
    assert_eq!(net + plat + org, 10 * USDC);
    assert_eq!(refunds, 0);
}

#[test]
fn sweep_dust_requires_a_final_pool_and_is_idempotent() {
    let c = setup();
    let pool = c.pool(0);
    assert!(c.gb.try_sweep_dust(&pool).is_err());
    let t = c.fill_standard(pool);
    assert!(c.gb.try_sweep_dust(&pool).is_err());
    c.deliver(pool, 420);
    for m in &t {
        c.gb.confirm_pickup(m, &pool);
    }
    c.gb.settle(&pool);
    for m in &t {
        c.gb.claim_refund(m, &pool);
    }
    assert_eq!(c.gb.sweep_dust(&pool), 0);
    assert_eq!(c.gb.pool(&pool).state, PoolState::Settled);
}

#[test]
fn state_guards_reject_out_of_order_calls() {
    let c = setup();
    let pool = c.pool(0);
    let stranger = c.trader();
    // nothing committed yet
    assert!(c.gb.try_close_early(&c.organizer, &pool).is_err());
    assert!(c.gb.try_withdraw_commitment(&stranger, &pool).is_err());
    assert!(c.gb.try_member_confirm_delivery(&stranger, &pool).is_err());
    assert!(c.gb.try_confirm_pickup(&stranger, &pool).is_err());
    assert!(c.gb.try_settle(&pool).is_err());
    assert!(c.gb.try_claim_refund(&stranger, &pool).is_err());
    assert!(c.gb.try_push_refunds(&pool, &5).is_err());
    assert!(c.gb.try_accept(&c.supplier, &pool, &0).is_err());
    assert!(c
        .gb
        .try_reject(&c.supplier, &pool, &None::<Symbol>)
        .is_err());
    assert!(c.gb.try_fail_accept(&pool).is_err());
    assert!(c.gb.try_dispatch(&c.supplier, &pool, &None).is_err());
    assert!(c.gb.try_fail_delivery(&pool).is_err());
    assert!(c
        .gb
        .try_confirm_delivery(&c.organizer, &pool, &1, &h(&c.env, 5))
        .is_err());
    assert!(c.gb.try_allocate_shortfall(&pool, &5).is_err());
    // below MOQ the organizer cannot close early
    c.gb.commit(&stranger, &pool, &10);
    assert!(c.gb.try_close_early(&c.organizer, &pool).is_err());
    // wrong callers on a filled pool
    c.gb.commit(&c.trader(), &pool, &100);
    c.gb.close_early(&c.organizer, &pool);
    assert!(c.gb.try_close_early(&c.organizer, &pool).is_err());
    assert!(c.gb.try_accept(&stranger, &pool, &0).is_err());
    assert!(c.gb.try_reject(&stranger, &pool, &None::<Symbol>).is_err());
    assert!(c.gb.try_commit(&stranger, &pool, &1).is_err());
    assert!(c.gb.try_cancel_pool(&stranger, &pool).is_err());
    c.gb.accept(&c.supplier, &pool, &0);
    assert!(c.gb.try_dispatch(&stranger, &pool, &None).is_err());
    c.gb.dispatch(&c.supplier, &pool, &None);
    assert!(c
        .gb
        .try_confirm_delivery(&stranger, &pool, &110, &h(&c.env, 5))
        .is_err());
    assert!(c
        .gb
        .try_confirm_delivery(&c.organizer, &pool, &9999, &h(&c.env, 5))
        .is_err());
    assert!(c
        .gb
        .try_confirm_pickup(&Address::generate(&c.env), &pool)
        .is_err());
}

#[test]
fn commit_limits_are_enforced() {
    let c = setup();
    let pool = c.pool(0);
    let t = c.trader();
    assert!(c.gb.try_commit(&t, &pool, &251).is_err()); // over per-member share
    assert!(c.gb.try_increase(&t, &pool, &1).is_err()); // never committed
    c.gb.commit(&t, &pool, &250);
    assert!(c.gb.try_increase(&t, &pool, &1).is_err());
    let u = c.trader();
    c.gb.commit(&u, &pool, &250);
    let v = c.trader();
    assert!(c.gb.try_commit(&v, &pool, &1).is_err()); // pool max 500
}

#[test]
fn max_members_per_pool_enforced_at_201() {
    let c = setup();
    let pool = c.pool(0);

    // Add 200 members (the default max_members_per_pool limit)
    let members: Vec<Address> = (0..200).map(|_| c.trader()).collect();
    for member in &members {
        c.gb.commit(member, &pool, &1); // Each commits 1 unit
    }

    let p = c.gb.pool(&pool);
    assert_eq!(p.member_count, 200);
    assert_eq!(p.listed_members, 200);

    // The 201st distinct member should be rejected with TooManyMembers error
    let member_201 = c.trader();
    assert!(c.gb.try_commit(&member_201, &pool, &1).is_err());

    // But an existing member can still increase their commitment
    c.gb.increase(&members[0], &pool, &5);
    let commitment = c.gb.commitment(&pool, &members[0]).unwrap();
    assert_eq!(commitment.units, 6); // 1 initial + 5 increase

    // Verify the limit is correctly documented in params
    let params = c.cfg.get_params();
    assert_eq!(params.max_members_per_pool, 200);
}

#[test]
fn double_pickup_confirmation_is_rejected() {
    let c = setup();
    let pool = c.pool(0);
    let t = c.fill_standard(pool);
    c.deliver(pool, 420);
    c.gb.confirm_pickup(&t[0], &pool);
    assert!(c.gb.try_confirm_pickup(&t[0], &pool).is_err());
}

/// #139 — sweep_dust is blocked while a dispute is open (frozen_amount > 0).
/// Token conservation: the contract balance after the dispute is resolved and
/// all refunds are claimed must be exactly zero.
#[test]
fn sweep_dust_blocked_while_dispute_unresolved_then_zero_after_resolution() {
    let c = setup();
    let pool = c.pool(0);
    let t = c.fill_standard(pool);
    c.deliver(pool, 420);

    // Open a dispute — this freezes a portion of the escrow.
    let dispute_id = c
        .dis
        .open(&t[0], &pool, &DisputeReason::Damaged, &10, &h(&c.env, 3));
    let frozen = c.gb.pool(&pool).frozen_amount;
    assert!(frozen > 0, "opening a dispute must freeze funds");

    // Pool is not yet final (still Delivered), so sweep must fail on state.
    assert!(
        c.gb.try_sweep_dust(&pool).is_err(),
        "sweep_dust must be blocked before the pool is settled"
    );

    // Settle the pool — the frozen slice is withheld so frozen_amount stays non-zero.
    c.advance(48 * 3600);
    c.gb.settle(&pool);
    assert!(
        c.gb.try_sweep_dust(&pool).is_err(),
        "sweep_dust must be blocked while frozen_amount > 0"
    );

    // Resolve the dispute in the member's favour (partial credit).
    c.dis.resolve(
        &c.arbiter,
        &dispute_id,
        &Outcome::RefundMember(5),
        &h(&c.env, 4),
    );
    assert_eq!(
        c.gb.pool(&pool).frozen_amount,
        0,
        "resolving the dispute must clear frozen_amount"
    );

    // All members claim their refunds.
    let mut total_refunded: i128 = 0;
    for m in &t {
        total_refunded += c.gb.claim_refund(m, &pool);
    }
    assert!(
        total_refunded > 0,
        "members must receive refunds after settlement"
    );

    // Now sweep is allowed and moves only true rounding dust (may be zero).
    let dust = c.gb.sweep_dust(&pool);
    assert!(dust >= 0, "dust must be non-negative");

    // Token conservation: nothing left in the contract.
    assert_eq!(
        c.bal(&c.gb.address),
        0,
        "contract balance must be zero after all refunds and sweep"
    );
}

/// #139 — repeated sweeps on an already-swept pool move zero tokens.
/// A second sweep is harmless and returns 0 without panicking.
#[test]
fn repeated_sweep_dust_moves_zero() {
    let c = setup();
    let pool = c.pool(0);
    let t = c.fill_standard(pool);
    c.deliver(pool, 420);

    // Open and immediately resolve a dispute so the pool ends up clean.
    let dispute_id = c
        .dis
        .open(&t[1], &pool, &DisputeReason::Short, &5, &h(&c.env, 3));
    c.dis.resolve(
        &c.arbiter,
        &dispute_id,
        &Outcome::RefundMember(5),
        &h(&c.env, 4),
    );

    c.advance(48 * 3600);
    c.gb.settle(&pool);

    // Drain all refunds.
    for m in &t {
        c.gb.claim_refund(m, &pool);
    }

    // First sweep: takes whatever dust remains (may be zero).
    let first = c.gb.sweep_dust(&pool);
    assert!(first >= 0);

    // Second sweep on the same pool: must return 0 and not transfer any tokens.
    let treasury_before = c.bal(&c.cfg.treasury());
    let second = c.gb.sweep_dust(&pool);
    assert_eq!(second, 0, "second sweep must return zero");
    assert_eq!(
        c.bal(&c.cfg.treasury()),
        treasury_before,
        "second sweep must not move any tokens to treasury"
    );
}

#[test]
fn member_count_tracks_withdrawals_and_rejoining() {
    let c = setup();
    let pool = c.pool(0);

    // Initial state: 0 members
    assert_eq!(c.gb.pool(&pool).member_count, 0);

    // Step 1: Member A commits 60 units -> member_count becomes 1
    let m_a = c.trader();
    c.gb.commit(&m_a, &pool, &60);
    assert_eq!(c.gb.pool(&pool).member_count, 1);

    // Step 2: Member B commits 30 units -> member_count becomes 2
    let m_b = c.trader();
    c.gb.commit(&m_b, &pool, &30);
    assert_eq!(c.gb.pool(&pool).member_count, 2);

    // Step 3: Member B withdraws all units (below lock, within tier 0)
    // -> Pool.member_count decrements to 1
    c.gb.withdraw_commitment(&m_b, &pool);
    assert_eq!(c.gb.pool(&pool).member_count, 1);

    // Step 4: Member B returns and commits 30 units again
    // -> Member who withdraws and returns is counted once: member_count becomes 2
    c.gb.commit(&m_b, &pool, &30);
    assert_eq!(c.gb.pool(&pool).member_count, 2);

    // Step 5: Member A withdraws all units -> member_count decrements to 1
    c.gb.withdraw_commitment(&m_a, &pool);
    assert_eq!(c.gb.pool(&pool).member_count, 1);

    // Step 6: Member B withdraws all units -> member_count decrements to 0
    c.gb.withdraw_commitment(&m_b, &pool);
    assert_eq!(c.gb.pool(&pool).member_count, 0);

    // Step 7: Member A returns -> member_count becomes 1
    c.gb.commit(&m_a, &pool, &60);
    assert_eq!(c.gb.pool(&pool).member_count, 1);
}

/// Event names published in `c.env`, taken from topic index 1 of each contract event
/// (`sp_common::events::emit` publishes `(contract, event, key)`).
fn collect_emitted(c: &Ctx, into: &mut BTreeSet<String>) {
    for event in c.env.events().all().events() {
        let xdr::ContractEventBody::V0(ref v0) = event.body;
        if v0.topics.len() >= 2 {
            if let xdr::ScVal::Symbol(sym) = &v0.topics[1] {
                into.insert(sym.to_utf8_string_lossy());
            }
        }
    }
}

/// Documented in `artifacts/events.json` but not reachable from the scenario harness:
/// - `key_add` / `key_rm` — emitted by each user's passkey wallet, not by a SorobanPool
///   core contract (the indexer does not watch wallets).
/// - `upgraded` — `config.upgrade` requires a previously uploaded wasm hash
///   (`update_current_contract_wasm` fails with "Wasm does not exist"), and the harness
///   does not carry a wasm blob to upload.
const ALLOWED_UNEMITTED: &[&str] = &["key_add", "key_rm", "upgraded"];

/// #372 — every event named in `artifacts/events.json` (mirrored by
/// `sp_common::events::ALL_EVENTS`) is emitted by at least one scenario flow.
/// The failure message lists the unemitted events so a new documented event that
/// nobody exercises is reported instead of silently rotting.
#[test]
fn every_documented_event_is_emitted_by_a_scenario() {
    let mut emitted: BTreeSet<String> = BTreeSet::new();

    // ---- config: params, pause/unpause, admin handoff ----
    {
        let c = setup();
        c.cfg.set_params(&c.cfg.get_params());
        c.cfg.pause(&c.admin, &symbol_short!("commit"));
        c.cfg.unpause(&symbol_short!("commit"));
        let new_admin = Address::generate(&c.env);
        c.cfg.propose_admin(&new_admin);
        c.cfg.accept_admin();
        collect_emitted(&c, &mut emitted);
    }

    // ---- registry: revoke, suspend, unsuspend, close (register/attest from setup) ----
    {
        let c = setup();
        let u = c.trader();
        c.reg.revoke(&c.admin, &u, &Role::Trader, &symbol_short!("manual"));
        c.reg.suspend(&c.admin, &u, &Role::Trader, &symbol_short!("abuse"));
        c.reg.unsuspend(&c.admin, &u, &Role::Trader);
        c.reg.close(&c.admin, &u, &Role::Trader, &symbol_short!("done"));
        collect_emitted(&c, &mut emitted);
    }

    // ---- bond: deposit + withdraw ----
    {
        let c = setup();
        c.bond.deposit(&c.supplier, &(10 * USDC));
        c.bond.withdraw(&c.supplier, &(10 * USDC));
        collect_emitted(&c, &mut emitted);
    }

    // ---- group_buy happy path: pool_new, committed, tier_up, filled, accepted,
    //      dispatch, delivered, settled, pickup, refund ----
    {
        let c = setup();
        let pool = c.pool(0);
        let t = c.fill_standard(pool);
        c.deliver(pool, 420);
        c.advance(48 * 3600);
        c.gb.settle(&pool);
        for m in &t {
            c.gb.confirm_pickup(m, &pool);
        }
        c.gb.push_refunds(&pool, &50);
        collect_emitted(&c, &mut emitted);
    }

    // ---- commit_up + withdrawn ----
    {
        let c = setup();
        let pool = c.pool(0);
        let t = c.trader();
        c.gb.commit(&t, &pool, &10);
        c.gb.increase(&t, &pool, &5);
        c.gb.withdraw_commitment(&t, &pool);
        collect_emitted(&c, &mut emitted);
    }

    // ---- expired + cancelled ----
    {
        let c = setup();
        let expiring = c.pool(0);
        let t = c.trader();
        c.gb.commit(&t, &expiring, &10);
        c.advance(3 * DAY);
        c.gb.close(&expiring);
        let cancelled = c.pool(0);
        c.gb.cancel_pool(&c.organizer, &cancelled);
        collect_emitted(&c, &mut emitted);
    }

    // ---- shortfall: delivered + shortfall + alloc_ok + settled + refund ----
    {
        let c = setup();
        let pool = c.pool(0);
        c.fill_standard(pool);
        c.deliver(pool, 300);
        assert!(c.gb.allocate_shortfall(&pool, &50));
        c.advance(48 * 3600);
        c.gb.settle(&pool);
        c.gb.push_refunds(&pool, &50);
        collect_emitted(&c, &mut emitted);
    }

    // ---- supplier reject: rejected + failed (via end_refundable) ----
    {
        let c = setup();
        let pool = c.pool(0);
        c.fill_standard(pool);
        c.gb.reject(&c.supplier, &pool, &Some(symbol_short!("quality")));
        collect_emitted(&c, &mut emitted);
    }

    // ---- supplier no-accept: failed ----
    {
        let c = setup();
        let pool = c.pool(0);
        c.fill_standard(pool);
        c.advance(24 * 3600 + 1);
        c.gb.fail_accept(&pool);
        collect_emitted(&c, &mut emitted);
    }

    // ---- supplier no-deliver with advance: accepted, advance, failed, slashed ----
    {
        let c = setup();
        let mut p = c.cfg.get_params();
        p.advance_enabled = true;
        p.supplier_advance_bp.set(0, 2000);
        c.cfg.set_params(&p);
        c.bond.deposit(&c.supplier, &(100 * USDC));
        let pool = c.pool(0);
        c.fill_standard(pool);
        c.gb.accept(&c.supplier, &pool, &1000);
        c.advance(5 * DAY + 2 * DAY + 1);
        c.gb.fail_delivery(&pool);
        collect_emitted(&c, &mut emitted);
    }

    // ---- disputes: d_open, d_evid, d_resolve ----
    {
        let c = setup();
        let pool = c.pool(0);
        let t = c.fill_standard(pool);
        c.deliver(pool, 420);
        let id = c.dis.open(
            &t[0],
            &pool,
            &DisputeReason::Damaged,
            &10,
            &h(&c.env, 3),
        );
        c.dis.add_evidence(&c.supplier, &id, &h(&c.env, 6));
        c.dis.resolve(
            &c.arbiter,
            &id,
            &Outcome::RefundMember(5),
            &h(&c.env, 4),
        );
        collect_emitted(&c, &mut emitted);
    }

    // ---- disputes: d_timeout ----
    {
        let c = setup();
        let pool = c.pool(0);
        let t = c.fill_standard(pool);
        c.deliver(pool, 420);
        let id = c.dis.open(
            &t[0],
            &pool,
            &DisputeReason::Short,
            &10,
            &h(&c.env, 3),
        );
        c.advance(5 * 24 * 3600 + 1);
        c.dis.timeout(&id);
        collect_emitted(&c, &mut emitted);
    }

    // ---- reputation: rep_upd (from pickup) + rep_corrected ----
    {
        let c = setup();
        let pool = c.pool(0);
        let t = c.fill_standard(pool);
        c.deliver(pool, 420);
        c.gb.confirm_pickup(&t[0], &pool);
        c.rep.correct(
            &c.admin,
            &t[0],
            &Role::Trader,
            &symbol_short!("pickup"),
            &1,
            &symbol_short!("fix"),
        );
        collect_emitted(&c, &mut emitted);
    }

    let missing: Vec<&str> = ALL_EVENTS
        .iter()
        .copied()
        .filter(|e| !emitted.contains(*e))
        .collect();
    let unexpected: Vec<&str> = missing
        .iter()
        .copied()
        .filter(|e| !ALLOWED_UNEMITTED.contains(e))
        .collect();
    assert!(
        unexpected.is_empty(),
        "events documented in artifacts/events.json but never emitted by any scenario: {:?}\n\
         full unemitted list: {:?}\n\
         add a scenario flow for each, or record a documented exception in ALLOWED_UNEMITTED",
        unexpected, missing
    );
}
