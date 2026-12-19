use super::*;
use config::{Config, ConfigClient};
use soroban_sdk::testutils::{Address as _, Events as _, Ledger};

struct Ctx {
    env: Env,
    bond: SupplierBondClient<'static>,
    gb: Address,
    usdc: token::Client<'static>,
    cfg: ConfigClient<'static>,
    admin: Address,
    supplier: Address,
}

fn setup() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let issuer = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(issuer);
    let cfg_id = env.register(Config, (&admin, sac.address(), Address::generate(&env)));
    let gb = Address::generate(&env);
    let cfg = ConfigClient::new(&env, &cfg_id);
    cfg.set_address(&keys::GROUP_BUY, &gb);
    let bond_id = env.register(SupplierBond, (&cfg_id,));
    let supplier = Address::generate(&env);
    token::StellarAssetClient::new(&env, &sac.address()).mint(&supplier, &1_000);
    Ctx {
        bond: SupplierBondClient::new(&env, &bond_id),
        usdc: token::Client::new(&env, &sac.address()),
        cfg,
        env,
        admin,
        gb,
        supplier,
    }
}

#[test]
fn deposit_withdraw_free_only() {
    let c = setup();
    c.bond.deposit(&c.supplier, &500);
    assert_eq!(c.bond.bond_of(&c.supplier), (500, 0));
    c.bond.reserve_for_advance(&c.gb, &c.supplier, &200);
    assert!(c.bond.try_withdraw(&c.supplier, &301).is_err());
    c.bond.withdraw(&c.supplier, &300);
    assert_eq!(c.usdc.balance(&c.supplier), 800);
    assert_eq!(c.bond.bond_of(&c.supplier), (200, 200));
}

#[test]
fn tiny_amounts_round_trip_and_invalid_amounts_are_named_errors() {
    let c = setup();
    let before = c.usdc.balance(&c.supplier);
    c.bond.deposit(&c.supplier, &1);
    c.bond.withdraw(&c.supplier, &1);
    assert_eq!(c.usdc.balance(&c.supplier), before);
    assert!(c.bond.try_deposit(&c.supplier, &0).is_err());
    assert!(c.bond.try_deposit(&c.supplier, &-1).is_err());
    c.bond.deposit(&c.supplier, &1);
    assert!(c.bond.try_deposit(&c.supplier, &i128::MAX).is_err());
    assert!(c.bond.try_withdraw(&c.supplier, &0).is_err());
    assert!(c.bond.try_withdraw(&c.supplier, &-1).is_err());
}

#[test]
fn reserve_needs_free_bond_and_group_buy() {
    let c = setup();
    c.bond.deposit(&c.supplier, &100);
    assert!(c
        .bond
        .try_reserve_for_advance(&c.gb, &c.supplier, &101)
        .is_err());
    let stranger = Address::generate(&c.env);
    assert!(c
        .bond
        .try_reserve_for_advance(&stranger, &c.supplier, &10)
        .is_err());
    c.bond.reserve_for_advance(&c.gb, &c.supplier, &60);
    assert!(c.bond.try_release_advance(&c.gb, &c.supplier, &61).is_err());
    c.bond.release_advance(&c.gb, &c.supplier, &60);
    assert_eq!(c.bond.bond_of(&c.supplier), (100, 0));
}

#[test]
fn slash_pays_caller_and_caps_at_total() {
    let c = setup();
    c.bond.deposit(&c.supplier, &100);
    c.bond.reserve_for_advance(&c.gb, &c.supplier, &80);
    assert_eq!(c.bond.slash(&c.gb, &c.supplier, &80), 80);
    assert_eq!(c.usdc.balance(&c.gb), 80);
    assert_eq!(c.bond.bond_of(&c.supplier), (20, 0));
    assert_eq!(c.bond.slash(&c.gb, &c.supplier, &50), 20); // capped at what is left
    assert_eq!(c.env.events().all().events().len(), 2);
}

#[test]
fn slash_blocks_withdrawals_but_not_deposits_until_cooldown_ends() {
    let c = setup();
    c.bond.deposit(&c.supplier, &500);
    c.bond.slash(&c.gb, &c.supplier, &100);
    assert!(c.bond.try_withdraw(&c.supplier, &1).is_err());
    c.bond.deposit(&c.supplier, &50);
    c.env
        .ledger()
        .set_timestamp(c.cfg.get_params().bond_withdraw_cooldown_secs + 1);
    c.bond.withdraw(&c.supplier, &1);
}

fn summary(free: i128, reserved: i128, last_slashed_at: u64) -> BondSummary {
    BondSummary {
        free,
        reserved,
        last_slashed_at,
    }
}

#[test]
fn bond_summary_of_unknown_supplier_is_empty() {
    let c = setup();
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(0, 0, 0));
}

#[test]
fn bond_summary_matches_bond_of_through_every_mutation() {
    let c = setup();
    let check = |slashed_at: u64| {
        let (total, reserved) = c.bond.bond_of(&c.supplier);
        let s = c.bond.bond_summary(&c.supplier);
        assert_eq!(s.free + s.reserved, total);
        assert_eq!(s.reserved, reserved);
        assert_eq!(s.free, total - reserved);
        assert_eq!(s.last_slashed_at, slashed_at);
    };
    check(0);
    c.bond.deposit(&c.supplier, &500);
    check(0);
    c.bond.reserve_for_advance(&c.gb, &c.supplier, &200);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(300, 200, 0));
    check(0);
    c.bond.release_advance(&c.gb, &c.supplier, &50);
    check(0);
    c.bond.withdraw(&c.supplier, &100);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(250, 150, 0));
    check(0);

    c.env.ledger().set_timestamp(1_234);
    c.bond.slash(&c.gb, &c.supplier, &120);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(250, 30, 1_234));
    check(1_234);

    // A later slash moves the timestamp; a slash that takes nothing does not.
    c.env.ledger().set_timestamp(2_000);
    c.bond.slash(&c.gb, &c.supplier, &1);
    check(2_000);
    c.bond.slash(&c.gb, &c.supplier, &i128::MAX);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(0, 0, 2_000));
    c.env.ledger().set_timestamp(3_000);
    c.bond.slash(&c.gb, &c.supplier, &5);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(0, 0, 2_000));
}

#[test]
fn bond_summary_is_per_supplier() {
    let c = setup();
    let other = Address::generate(&c.env);
    token::StellarAssetClient::new(&c.env, &c.usdc.address).mint(&other, &100);
    c.bond.deposit(&c.supplier, &500);
    c.bond.deposit(&other, &100);
    c.env.ledger().set_timestamp(77);
    c.bond.slash(&c.gb, &c.supplier, &10);
    assert_eq!(c.bond.bond_summary(&c.supplier), summary(490, 0, 77));
    assert_eq!(c.bond.bond_summary(&other), summary(100, 0, 0));
}

/// Slashing never splits an amount: whatever is taken leaves the bond and reaches the caller in one
/// transfer, so odd amounts leave no remainder anywhere.
#[test]
fn odd_slash_amounts_distribute_exactly() {
    let c = setup();
    let sac = token::StellarAssetClient::new(&c.env, &c.usdc.address);
    for deposit in [1i128, 3, 7, 21, 51] {
        for reserved in [0i128, 1, deposit / 2, deposit] {
            let mut amount = 1i128;
            while amount <= deposit + 4 {
                // A fresh supplier per case keeps the one shared environment.
                let supplier = Address::generate(&c.env);
                let base = c.usdc.balance(&c.bond.address);
                sac.mint(&supplier, &deposit);
                c.bond.deposit(&supplier, &deposit);
                if reserved > 0 {
                    c.bond.reserve_for_advance(&c.gb, &supplier, &reserved);
                }
                let held_before = c.usdc.balance(&c.bond.address);
                let caller_before = c.usdc.balance(&c.gb);

                let slashed = c.bond.slash(&c.gb, &supplier, &amount);

                let expected = amount.min(deposit);
                assert_eq!(slashed, expected, "slash {amount} of {deposit}");
                // Total out equals the slashed amount, and equals what the bond lost.
                assert_eq!(c.usdc.balance(&c.gb) - caller_before, slashed);
                assert_eq!(held_before - c.usdc.balance(&c.bond.address), slashed);
                let (total, left_reserved) = c.bond.bond_of(&supplier);
                assert_eq!(total, deposit - slashed);
                assert_eq!(left_reserved, (reserved - amount).max(0));
                // Drain the rest so the bond contract's balance stays equal to the books.
                c.env.ledger().set_timestamp(u64::MAX / 2);
                c.bond.release_advance(&c.gb, &supplier, &left_reserved);
                if total > 0 {
                    c.bond.withdraw(&supplier, &total);
                }
                assert_eq!(c.usdc.balance(&c.bond.address), base);
                c.env.ledger().set_timestamp(0);
                amount += 2;
            }
        }
    }
}

/// An odd amount split across slashes in any order adds up to the same total out.
#[test]
fn repeated_odd_slashes_sum_to_the_amount_taken() {
    let c = setup();
    c.bond.deposit(&c.supplier, &1_000);
    let mut out = 0;
    for amount in [1i128, 3, 5, 7, 11, 13, 17, 19, 23] {
        out += c.bond.slash(&c.gb, &c.supplier, &amount);
    }
    assert_eq!(out, 99);
    assert_eq!(c.usdc.balance(&c.gb), out);
    assert_eq!(c.bond.bond_of(&c.supplier).0, 1_000 - out);
    // Asking for an odd amount past the end pays out only what is left, and the rest is not owed.
    assert_eq!(c.bond.slash(&c.gb, &c.supplier, &2_001), 901);
    assert_eq!(c.usdc.balance(&c.gb), 1_000);
    assert_eq!(c.usdc.balance(&c.bond.address), 0);
    assert_eq!(c.bond.bond_of(&c.supplier), (0, 0));
/// Every balance a rejected call could have moved: supplier wallet, the bond contract's wallet and the bond record.
fn snapshot(c: &Ctx) -> (i128, i128, (i128, i128)) {
    (
        c.usdc.balance(&c.supplier),
        c.usdc.balance(&c.bond.address),
        c.bond.bond_of(&c.supplier),
    )
}

#[test]
fn non_positive_amounts_never_reach_the_token() {
    let c = setup();
    c.bond.deposit(&c.supplier, &400);
    let before = snapshot(&c);
    let events_before = c.env.events().all().events().len();
    for amount in [0, -1, -400, i128::MIN] {
        assert_eq!(
            c.bond.try_deposit(&c.supplier, &amount),
            Err(Ok(Error::InvalidAmount.into())),
            "deposit {amount}"
        );
        assert_eq!(
            c.bond.try_withdraw(&c.supplier, &amount),
            Err(Ok(Error::InvalidAmount.into())),
            "withdraw {amount}"
        );
    }
    // No transfer happened: both wallets and the bond record are untouched, and no event was emitted.
    assert_eq!(snapshot(&c), before);
    assert_eq!(c.env.events().all().events().len(), events_before);
}

#[test]
fn slash_is_restricted_to_the_group_buy_that_executes_dispute_outcomes() {
    let c = setup();
    c.bond.deposit(&c.supplier, &300);
    let disputes = Address::generate(&c.env);
    c.cfg.set_address(&keys::DISPUTES, &disputes);
    let stranger = Address::generate(&c.env);
    let before = snapshot(&c);

    // Caller matrix: the admin, the supplier, the disputes contract itself and a stranger are all refused.
    for (who, caller) in [
        ("admin", &c.admin),
        ("supplier", &c.supplier),
        ("disputes", &disputes),
        ("stranger", &stranger),
    ] {
        assert_eq!(
            c.bond.try_slash(caller, &c.supplier, &100),
            Err(Ok(Error::NotGroupBuy.into())),
            "{who} must not slash"
        );
    }
    assert_eq!(snapshot(&c), before);
    assert_eq!(c.usdc.balance(&c.admin), 0);

    // group_buy (which only slashes after the disputes contract resolves) succeeds and is paid.
    assert_eq!(c.bond.slash(&c.gb, &c.supplier, &100), 100);
    assert_eq!(c.usdc.balance(&c.gb), 100);
    assert_eq!(c.bond.bond_of(&c.supplier), (200, 0));
}

#[test]
fn withdraw_is_capped_at_the_free_balance_while_funds_are_reserved() {
    let c = setup();
    c.bond.deposit(&c.supplier, &500);
    c.bond.reserve_for_advance(&c.gb, &c.supplier, &200);
    // free = 500 - 200 = 300
    let before = snapshot(&c);

    for over in [301, 500, 1_000] {
        assert_eq!(
            c.bond.try_withdraw(&c.supplier, &over),
            Err(Ok(Error::InsufficientFreeBond.into())),
            "withdraw {over}"
        );
    }
    assert_eq!(snapshot(&c), before);

    // Exactly the free balance succeeds and leaves the reserved amount untouched.
    c.bond.withdraw(&c.supplier, &300);
    assert_eq!(c.bond.bond_of(&c.supplier), (200, 200));
    assert_eq!(c.usdc.balance(&c.supplier), 1_000 - 500 + 300);
    assert_eq!(c.usdc.balance(&c.bond.address), 200);

    // Nothing free is left, so even one unit is refused and the reservation still stands.
    assert_eq!(
        c.bond.try_withdraw(&c.supplier, &1),
        Err(Ok(Error::InsufficientFreeBond.into()))
    );
    assert_eq!(c.bond.bond_of(&c.supplier), (200, 200));
}

#[test]
fn bond_rejects_reserve_when_group_buy_address_unset() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let issuer = Address::generate(&env);
    let sac = env.register_stellar_asset_contract_v2(issuer);
    // Register config without wiring the group_buy address
    let cfg_id = env.register(Config, (&admin, sac.address(), Address::generate(&env)));
    let bond_id = env.register(SupplierBond, (&cfg_id,));
    let bond = SupplierBondClient::new(&env, &bond_id);

    let supplier = Address::generate(&env);
    let caller = Address::generate(&env);
    // reserve_for_advance checks the caller against cfg.get_address("group_buy") — not set
    assert!(
        bond.try_reserve_for_advance(&caller, &supplier, &100).is_err(),
        "expected error when group_buy address is unset"
    );
}
