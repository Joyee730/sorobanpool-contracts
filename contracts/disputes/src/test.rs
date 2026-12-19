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
