use super::*;
use config::{Config, ConfigClient};
use soroban_sdk::testutils::Address as _;
use soroban_sdk::vec;

struct Ctx {
    env: Env,
    reg: RegistryClient<'static>,
    cfg: ConfigClient<'static>,
    admin: Address,
}

fn setup() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let cfg_id = env.register(
        Config,
        (&admin, Address::generate(&env), Address::generate(&env)),
    );
    let reg_id = env.register(Registry, (&cfg_id,));
    Ctx {
        reg: RegistryClient::new(&env, &reg_id),
        cfg: ConfigClient::new(&env, &cfg_id),
        env,
        admin,
    }
}

fn h(env: &Env, b: u8) -> BytesN<32> {
    BytesN::from_array(env, &[b; 32])
}

#[test]
fn register_attest_suspend_cycle() {
    let c = setup();
    let user = Address::generate(&c.env);
    let attestor = Address::generate(&c.env);
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Unregistered);
    c.reg.register(
        &user,
        &Role::Trader,
        &h(&c.env, 1),
        &Some(symbol_short!("wuse")),
    );
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Registered);
    assert_eq!(c.reg.cluster_of(&user), Some(symbol_short!("wuse")));
    assert!(c
        .reg
        .try_register(&user, &Role::Trader, &h(&c.env, 1), &None)
        .is_err());

    assert!(c
        .reg
        .try_attest(&attestor, &user, &Role::Trader, &h(&c.env, 2), &1)
        .is_err());
    c.cfg.set_attestor(&attestor, &true);
    assert!(c
        .reg
        .try_attest(&attestor, &user, &Role::Trader, &h(&c.env, 2), &0)
        .is_err());
    c.reg
        .attest(&attestor, &user, &Role::Trader, &h(&c.env, 2), &1);
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Verified);
    assert_eq!(c.reg.level(&user, &Role::Trader), 1);

    let stranger = Address::generate(&c.env);
    assert!(c
        .reg
        .try_suspend(&stranger, &user, &Role::Trader, &symbol_short!("fraud"))
        .is_err());
    c.reg
        .suspend(&c.admin, &user, &Role::Trader, &symbol_short!("fraud"));
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Suspended);
    assert!(c
        .reg
        .try_attest(&attestor, &user, &Role::Trader, &h(&c.env, 3), &2)
        .is_err());
    c.reg.unsuspend(&c.admin, &user, &Role::Trader);
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Verified);

    c.reg
        .revoke(&c.admin, &user, &Role::Trader, &symbol_short!("kyc_bad"));
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Registered);
    assert_eq!(c.reg.level(&user, &Role::Trader), 0);
}

#[test]
fn roles_are_independent() {
    let c = setup();
    let user = Address::generate(&c.env);
    c.reg.register(&user, &Role::Trader, &h(&c.env, 1), &None);
    assert_eq!(c.reg.status(&user, &Role::Supplier), Status::Unregistered);
    assert!(c.reg.try_unsuspend(&c.admin, &user, &Role::Trader).is_err());
}

#[test]
fn attestation_levels_are_bounded_per_role() {
    let c = setup();
    let attestor = Address::generate(&c.env);
    c.cfg.set_attestor(&attestor, &true);
    for (role, max) in [
        (Role::Trader, 2u32),
        (Role::Organizer, 2u32),
        (Role::Supplier, 3u32),
    ] {
        let user = Address::generate(&c.env);
        c.reg.register(&user, &role, &h(&c.env, 1), &None);
        c.reg.attest(&attestor, &user, &role, &h(&c.env, 2), &max);
        assert_eq!(c.reg.level(&user, &role), max);
        let next = Address::generate(&c.env);
        c.reg.register(&next, &role, &h(&c.env, 1), &None);
        assert!(c
            .reg
            .try_attest(&attestor, &next, &role, &h(&c.env, 3), &(max + 1))
            .is_err());
    }
}

#[test]
fn statuses_preserve_order_and_are_bounded() {
    let c = setup();
    let registered = Address::generate(&c.env);
    let suspended = Address::generate(&c.env);
    let unknown = Address::generate(&c.env);
    c.reg
        .register(&registered, &Role::Trader, &h(&c.env, 1), &None);
    c.reg
        .register(&suspended, &Role::Trader, &h(&c.env, 2), &None);
    c.reg
        .suspend(&c.admin, &suspended, &Role::Trader, &symbol_short!("test"));
    let users = vec![
        &c.env,
        registered.clone(),
        suspended.clone(),
        unknown.clone(),
    ];
    let statuses = c.reg.statuses(&users, &Role::Trader);
    assert_eq!(statuses.len(), 3);
    assert_eq!(statuses.get(0), Some(Status::Registered));
    assert_eq!(statuses.get(1), Some(Status::Suspended));
    assert_eq!(statuses.get(2), Some(Status::Unregistered));
    let mut too_many = Vec::new(&c.env);
    for _ in 0..65 {
        too_many.push_back(Address::generate(&c.env));
    }
    assert!(c.reg.try_statuses(&too_many, &Role::Trader).is_err());
}

#[test]
fn closed_roles_can_reregister_without_touching_reputation_storage() {
    let c = setup();
    let user = Address::generate(&c.env);
    c.reg.register(&user, &Role::Trader, &h(&c.env, 1), &None);
    c.reg
        .close(&c.admin, &user, &Role::Trader, &symbol_short!("retired"));
    c.reg.register(&user, &Role::Trader, &h(&c.env, 9), &None);
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Registered);
    assert_eq!(c.reg.level(&user, &Role::Trader), 0);
}

// Issue #331: Test attest by a non-attestor and by an attestor for an unregistered user.
#[test]
fn attest_fails_for_non_attestor_and_for_unregistered_user() {
    let c = setup();
    let attestor = Address::generate(&c.env);
    let user = Address::generate(&c.env);
    let unregistered = Address::generate(&c.env);

    // Non-attestor is rejected even when the target is registered.
    c.reg.register(&user, &Role::Trader, &h(&c.env, 1), &None);
    assert!(c
        .reg
        .try_attest(&attestor, &user, &Role::Trader, &h(&c.env, 2), &1)
        .is_err());

    // Make the attestor valid.
    c.cfg.set_attestor(&attestor, &true);

    // Attestor is rejected when the target has never registered.
    assert!(c
        .reg
        .try_attest(&attestor, &unregistered, &Role::Trader, &h(&c.env, 3), &1)
        .is_err());

    // Valid attestor + registered user succeeds.
    c.reg
        .attest(&attestor, &user, &Role::Trader, &h(&c.env, 4), &1);
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Verified);

// Issue #334: cluster_of lifecycle
#[test]
fn cluster_of_unset_set_and_cleared_on_reregister() {
    let c = setup();
    let user = Address::generate(&c.env);

    // Returns None before the user has ever registered.
    assert_eq!(c.reg.cluster_of(&user), None);

    // Returns the cluster symbol after registration with one.
    c.reg.register(
        &user,
        &Role::Trader,
        &h(&c.env, 1),
        &Some(symbol_short!("wuse")),
    );
    assert_eq!(c.reg.cluster_of(&user), Some(symbol_short!("wuse")));

    // After close + re-register without a cluster the value is None.
    c.reg
        .close(&c.admin, &user, &Role::Trader, &symbol_short!("retired"));
    c.reg.register(&user, &Role::Trader, &h(&c.env, 2), &None);
    assert_eq!(c.reg.cluster_of(&user), None);
}

// Issue #335: unsuspend only restores roles that were suspended, not closed
#[test]
fn unsuspend_on_closed_fails_and_level_is_preserved_through_suspension() {

// Issue #333: empty input returns empty output; maximum batch accepted; one over maximum rejected.
#[test]
fn statuses_empty_input_returns_empty() {
    let c = setup();
    let result = c.reg.statuses(&vec![&c.env], &Role::Trader);
    assert_eq!(result.len(), 0);
}

#[test]
fn statuses_max_batch_accepted() {
    let c = setup();
    let mut users = Vec::new(&c.env);
    for _ in 0..64 {
        users.push_back(Address::generate(&c.env));
    }
    let result = c.reg.statuses(&users, &Role::Trader);
    assert_eq!(result.len(), 64);
}

#[test]
fn statuses_one_over_max_rejected() {
    let c = setup();
    let mut users = Vec::new(&c.env);
    for _ in 0..65 {
        users.push_back(Address::generate(&c.env));
    }
    assert!(c.reg.try_statuses(&users, &Role::Trader).is_err());
}

// Issue #332: revoke lowers level, and attest is allowed again after revoke.
#[test]
fn revoke_lowers_level_and_subsequent_attest_allowed() {
    let c = setup();
    let attestor = Address::generate(&c.env);
    c.cfg.set_attestor(&attestor, &true);
    let user = Address::generate(&c.env);

    // unsuspend on Closed fails.
    c.reg.register(&user, &Role::Trader, &h(&c.env, 1), &None);
    c.reg
        .close(&c.admin, &user, &Role::Trader, &symbol_short!("retired"));
    assert_eq!(c.reg.status(&user, &Role::Trader), Status::Closed);
    assert!(c.reg.try_unsuspend(&c.admin, &user, &Role::Trader).is_err());

    // unsuspend on Suspended succeeds.
    let user2 = Address::generate(&c.env);
    c.reg.register(&user2, &Role::Trader, &h(&c.env, 2), &None);
    c.reg
        .attest(&attestor, &user2, &Role::Trader, &h(&c.env, 3), &2);
    assert_eq!(c.reg.level(&user2, &Role::Trader), 2);
    c.reg
        .suspend(&c.admin, &user2, &Role::Trader, &symbol_short!("fraud"));
    assert_eq!(c.reg.status(&user2, &Role::Trader), Status::Suspended);

    // Level must be unchanged after suspension.
    assert_eq!(c.reg.level(&user2, &Role::Trader), 2);

    c.reg.unsuspend(&c.admin, &user2, &Role::Trader);
    // Restores to Verified because level > 0.
    assert_eq!(c.reg.status(&user2, &Role::Trader), Status::Verified);
    // Level still unchanged after unsuspend.
    assert_eq!(c.reg.level(&user2, &Role::Trader), 2);

    c.reg.register(&user, &Role::Supplier, &h(&c.env, 1), &None);
    c.reg
        .attest(&attestor, &user, &Role::Supplier, &h(&c.env, 2), &2);
    assert_eq!(c.reg.level(&user, &Role::Supplier), 2);
    assert_eq!(c.reg.status(&user, &Role::Supplier), Status::Verified);

    // revoke drops level back to 0 and status back to Registered
    c.reg
        .revoke(&c.admin, &user, &Role::Supplier, &symbol_short!("kyc_exp"));
    assert_eq!(c.reg.level(&user, &Role::Supplier), 0);
    assert_eq!(c.reg.status(&user, &Role::Supplier), Status::Registered);

    // attest is accepted again after revoke
    c.reg
        .attest(&attestor, &user, &Role::Supplier, &h(&c.env, 3), &1);
    assert_eq!(c.reg.level(&user, &Role::Supplier), 1);
    assert_eq!(c.reg.status(&user, &Role::Supplier), Status::Verified);
}
