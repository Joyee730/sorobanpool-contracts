#![allow(unused_imports)]
use scenarios::*;
use soroban_sdk::testutils::Address as _;
use soroban_sdk::Address;
use sp_common::types::{PoolState, Role};

/// Contract error code of a failed `try_*` call.
#[allow(unused_macros)]
macro_rules! code {
    ($call:expr) => {
        $call.err().and_then(|r| r.ok()).map(|e| e.get_code())
    };
}

#[test]
fn a_member_cannot_claim_the_same_refund_twice() {
    let c = setup();
    let pool = c.pool(0);
    let members = c.fill_standard(pool);
    c.gb.reject(&c.supplier, &pool, &None);

    let before = c.bal(&members[0]);
    let escrow_before = c.gb.pool(&pool).escrow_balance;
    let refund = c.gb.claim_refund(&members[0], &pool);
    assert!(refund > 0);
    assert_eq!(c.bal(&members[0]), before + refund);
    assert_eq!(c.gb.pool(&pool).escrow_balance, escrow_before - refund);

    assert_eq!(
        code!(c.gb.try_claim_refund(&members[0], &pool)),
        Some(group_buy::Error::NothingToClaim as u32)
    );
    // The second attempt moved nothing.
    assert_eq!(c.bal(&members[0]), before + refund);
    assert_eq!(c.gb.pool(&pool).escrow_balance, escrow_before - refund);
    assert_eq!(c.gb.refundable_of(&pool, &members[0]), 0);
}

#[test]
fn a_refund_pushed_by_a_keeper_cannot_be_claimed_again() {
    let c = setup();
    let pool = c.pool(0);
    let members = c.fill_standard(pool);
    c.gb.reject(&c.supplier, &pool, &None);
    c.gb.push_refunds(&pool, &50);

    assert_eq!(
        code!(c.gb.try_claim_refund(&members[1], &pool)),
        Some(group_buy::Error::NothingToClaim as u32)
    );
}

fn delivered_pool(c: &Ctx) -> u64 {
    let pool = c.pool(0);
    c.fill_standard(pool);
    c.deliver(pool, 420);
    pool
}

#[test]
fn freeze_is_rejected_for_every_caller_except_the_disputes_contract() {
    let c = setup();
    let pool = delivered_pool(&c);
    let stranger = c.trader();

    for caller in [
        &stranger,
        &c.supplier,
        &c.organizer,
        &c.admin,
        &c.arbiter,
        &c.gb.address,
    ] {
        assert_eq!(
            code!(c.gb.try_freeze(caller, &pool, &USDC)),
            Some(group_buy::Error::NotDisputes as u32)
        );
    }
    assert_eq!(c.gb.pool(&pool).frozen_amount, 0);
}

#[test]
fn apply_outcome_is_rejected_for_every_caller_except_the_disputes_contract() {
    let c = setup();
    let pool = delivered_pool(&c);
    let stranger = c.trader();
    let before = c.gb.pool(&pool);

    for caller in [
        &stranger,
        &c.supplier,
        &c.organizer,
        &c.admin,
        &c.arbiter,
        &c.gb.address,
    ] {
        assert_eq!(
            code!(c
                .gb
                .try_apply_outcome(caller, &pool, &None::<Address>, &0, &0)),
            Some(group_buy::Error::NotDisputes as u32)
        );
    }
    assert_eq!(c.gb.pool(&pool), before);
}

/// The escrow always holds at least what is still owed plus what is frozen.
fn assert_invariant(c: &Ctx, pool: u64, step: &str) {
    let (expected, actual) = c.gb.escrow_invariant(&pool);
    assert!(
        actual >= expected,
        "escrow invariant broken after {step}: expected at least {expected}, holds {actual}"
    );
    // The contract holds at least the tokens its books claim for the pool.
    assert!(c.bal(&c.gb.address) >= actual, "token balance after {step}");
}

#[test]
fn escrow_invariant_holds_after_every_happy_path_transition() {
    let c = setup();
    let pool = c.pool(0);
    assert_invariant(&c, pool, "create");

    let t = [c.trader(), c.trader(), c.trader(), c.trader()];
    for (member, units) in t.iter().zip([60u32, 60, 100, 200]) {
        c.gb.commit(member, &pool, &units);
        assert_invariant(&c, pool, "commit");
    }

    c.advance(3 * DAY);
    c.gb.close(&pool);
    assert_invariant(&c, pool, "close");

    c.gb.accept(&c.supplier, &pool, &0);
    assert_invariant(&c, pool, "accept");
    c.gb.dispatch(&c.supplier, &pool, &None);
    assert_invariant(&c, pool, "dispatch");
    c.gb.confirm_delivery(&c.organizer, &pool, &420, &h(&c.env, 5));
    assert_invariant(&c, pool, "confirm_delivery");

    c.gb.confirm_pickup(&t[0], &pool);
    assert_invariant(&c, pool, "confirm_pickup");
    c.advance(48 * 3600);
    c.gb.settle(&pool);
    assert_invariant(&c, pool, "settle");

    for member in &t {
        c.gb.claim_refund(member, &pool);
        assert_invariant(&c, pool, "claim_refund");
    }
    c.gb.sweep_dust(&pool);
    assert_invariant(&c, pool, "sweep_dust");
    assert_eq!(c.gb.pool(&pool).state, PoolState::Settled);
    assert_eq!(c.bal(&c.gb.address), 0);
}
