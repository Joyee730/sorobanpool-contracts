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
