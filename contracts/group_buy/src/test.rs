use super::*;
use soroban_sdk::symbol_short;

#[test]
fn reject_reason_allow_list() {
    // Allowed reasons
    assert!(is_valid_reject_reason(&symbol_short!("no_stock")));
    assert!(is_valid_reject_reason(&symbol_short!("price_chg")));
    assert!(is_valid_reject_reason(&symbol_short!("quality")));
    assert!(is_valid_reject_reason(&symbol_short!("other")));

    // Disallowed reasons
    assert!(!is_valid_reject_reason(&symbol_short!("invalid")));
    assert!(!is_valid_reject_reason(&symbol_short!("random")));
    assert!(!is_valid_reject_reason(&symbol_short!("foo")));
}

#[cfg(test)]
mod unwired_config_tests {
    use super::*;
    use config::{Config, ConfigClient};
    use soroban_sdk::testutils::Address as _;
    use soroban_sdk::Env;

    /// Register config and group_buy: category is wired, but NO contract addresses set.
    fn setup_unwired() -> (Env, GroupBuyClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let usdc = Address::generate(&env);
        let treasury = Address::generate(&env);
        let cfg_id = env.register(Config, (&admin, &usdc, &treasury));
        // Wire only the category so create_pool reaches the registry address lookup
        let cfg = ConfigClient::new(&env, &cfg_id);
        cfg.set_category(&symbol_short!("rice"), &true);
        // Intentionally do NOT call cfg.set_address for registry / rep / bond / group_buy / disputes
        let gb_id = env.register(GroupBuy, (&cfg_id,));
        (env.clone(), GroupBuyClient::new(&env, &gb_id))
    }

    fn dummy_terms(env: &Env) -> PoolTerms {
        use soroban_sdk::{vec, BytesN};
        use sp_common::types::Tier;
        PoolTerms {
            supplier: Address::generate(env),
            offer_hash: BytesN::from_array(env, &[0u8; 32]),
            unit_label_hash: BytesN::from_array(env, &[0u8; 32]),
            category: symbol_short!("rice"),
            tiers: vec![env, Tier { min_units: 10, unit_price: 1_000_000 }],
            moq: 10,
            max_units: 100,
            max_per_member: 50,
            lead_time_secs: 86400,
            perishable: false,
        }
    }

    #[test]
    fn group_buy_rejects_create_pool_when_registry_address_unset() {
        let (env, gb) = setup_unwired();
        let organizer = Address::generate(&env);
        let hub_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
        let terms = dummy_terms(&env);
        // create_pool calls registry() which calls cfg.get_address("registry") — not set
        let result = gb.try_create_pool(
            &organizer,
            &terms,
            &hub_hash,
            &100u32,
            &None,
            &(env.ledger().timestamp() + 86400),
        );
        assert!(result.is_err(), "expected error when registry address is unset");
    }
}
