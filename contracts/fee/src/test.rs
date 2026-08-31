#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events},
    Address, Env, IntoVal, String, Symbol,
};

use crate::{
    events::FeeResetEventData,
    storage::{DEFAULT_FEE_BPS, DEFAULT_MIN_FEE},
    FeeContract, FeeContractClient,
};

fn setup() -> (Env, Address, FeeContractClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let token = Address::generate(&env);
    let treasury = Address::generate(&env);
    let contract_id = env.register(FeeContract, ());
    let client = FeeContractClient::new(&env, &contract_id);
    client.initialize(&admin, &token, &treasury, &500u32, &1u64);
    (env, admin, client)
}

// --- Tier tests (uncontested) ---

#[test]
fn test_set_user_tier_valid() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    let tier = Symbol::new(&env, "gold");
    client.set_user_tier(&admin, &user, &tier);
    let stored = client.get_user_tier(&user).unwrap();
    assert_eq!(stored, tier);
}

#[test]
fn test_set_user_tier_all_valid_tiers() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    for name in ["bronze", "silver", "gold", "platinum"] {
        let tier = Symbol::new(&env, name);
        client.set_user_tier(&admin, &user, &tier);
        assert_eq!(client.get_user_tier(&user).unwrap(), tier);
    }
}

#[test]
#[should_panic]
fn test_set_user_tier_invalid_tier_panics() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    let bad_tier = Symbol::new(&env, "diamond");
    client.set_user_tier(&admin, &user, &bad_tier);
}

#[test]
#[should_panic]
fn test_set_user_tier_unauthorized_panics() {
    let (env, _admin, client) = setup();
    let non_admin = Address::generate(&env);
    let user = Address::generate(&env);
    let tier = Symbol::new(&env, "silver");
    client.set_user_tier(&non_admin, &user, &tier);
}

#[test]
fn test_remove_user_tier() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    let tier = Symbol::new(&env, "platinum");
    client.set_user_tier(&admin, &user, &tier);
    assert!(client.get_user_tier(&user).is_some());
    client.remove_user_tier(&admin, &user);
    assert!(client.get_user_tier(&user).is_none());
}

#[test]
fn test_remove_user_tier_no_tier_is_noop() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    client.remove_user_tier(&admin, &user);
    assert!(client.get_user_tier(&user).is_none());
}

#[test]
#[should_panic]
fn test_remove_user_tier_unauthorized_panics() {
    let (env, admin, client) = setup();
    let non_admin = Address::generate(&env);
    let user = Address::generate(&env);
    let tier = Symbol::new(&env, "bronze");
    client.set_user_tier(&admin, &user, &tier);
    client.remove_user_tier(&non_admin, &user);
}

#[test]
fn test_get_user_tier_returns_none_when_unset() {
    let (env, _admin, client) = setup();
    let user = Address::generate(&env);
    assert!(client.get_user_tier(&user).is_none());
}

#[test]
fn test_tier_can_be_overwritten() {
    let (env, admin, client) = setup();
    let user = Address::generate(&env);
    client.set_user_tier(&admin, &user, &Symbol::new(&env, "bronze"));
    client.set_user_tier(&admin, &user, &Symbol::new(&env, "gold"));
    assert_eq!(
        client.get_user_tier(&user).unwrap(),
        Symbol::new(&env, "gold")
    );
}

// --- Init / config tests ---

#[test]
fn test_init_default() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let token = Address::generate(&env);
    let treasury = Address::generate(&env);
    let contract_id = env.register(FeeContract, ());
    let client = FeeContractClient::new(&env, &contract_id);
    client.init(&admin, &token, &treasury);
    assert_eq!(client.get_admin(), admin);
    assert_eq!(client.get_token(), token);
    assert_eq!(client.get_treasury(), treasury);
    assert_eq!(client.get_fee_bps(), 300);
}

#[test]
fn test_reset_fee_config_restores_defaults() {
    let (env, admin, client) = setup();
    client.set_fee_bps(&admin, &1000u32);
    client.set_min_fee(&admin, &100i128);
    assert_eq!(client.get_fee_bps(), 1000);
    assert_eq!(client.get_min_fee(), 100);
    client.reset_fee_config(&admin);
    assert_eq!(client.get_fee_bps(), 500);
    assert_eq!(client.get_min_fee(), 0);
}

#[test]
fn test_calculate_fee_amount() {
    let (_env, _admin, client) = setup();
    assert_eq!(client.calculate_fee_amount(&1000, &300), 30);
    assert_eq!(client.calculate_fee_amount(&500, &500), 25);
    assert_eq!(client.calculate_fee_amount(&100, &10000), 100);
}

#[test]
fn test_reset_fee_config_emits_event_with_restored_values() {
    let (env, admin, client) = setup();
    client.set_fee_bps(&admin, &1000u32);
    client.set_min_fee(&admin, &75i128);
    let _ = env.events().all();
    client.reset_fee_config(&admin);
    let events = env.events().all();
    let (_, topics, data) = events.last().unwrap();
    assert_eq!(
        topics,
        soroban_sdk::vec![
            &env,
            Symbol::new(&env, "fee").into_val(&env),
            Symbol::new(&env, "reset").into_val(&env)
        ]
    );
    let payload: FeeResetEventData = data.into_val(&env);
    assert_eq!(payload.admin, admin);
    assert_eq!(payload.fee_bps, DEFAULT_FEE_BPS);
    assert_eq!(payload.min_fee, DEFAULT_MIN_FEE);
    assert_eq!(payload.formatted_min_fee, String::from_str(&env, "0"));
}

#[test]
#[should_panic]
fn test_reset_fee_config_unauthorized_panics() {
    let (env, _admin, client) = setup();
    let non_admin = Address::generate(&env);
    client.reset_fee_config(&non_admin);
}

#[test]
#[should_panic]
fn test_calculate_fee_amount_overflow_panics() {
    let (_env, _admin, client) = setup();
    client.calculate_fee_amount(&i128::MAX, &10000);
}

// --- Validation unit tests ---

#[test]
fn test_validate_fee_bps_valid() {
    use crate::validation::validate_fee_bps;
    assert!(validate_fee_bps(0).is_ok());
    assert!(validate_fee_bps(500).is_ok());
    assert!(validate_fee_bps(10000).is_ok());
}

#[test]
fn test_validate_fee_bps_invalid() {
    use crate::validation::validate_fee_bps;
    use crate::FeeContractError;
    assert_eq!(
        validate_fee_bps(10001),
        Err(FeeContractError::InvalidConfig)
    );
    assert_eq!(
        validate_fee_bps(99999),
        Err(FeeContractError::InvalidConfig)
    );
}

#[test]
fn test_validate_min_fee_valid() {
    use crate::validation::validate_min_fee;
    assert!(validate_min_fee(0).is_ok());
    assert!(validate_min_fee(100).is_ok());
    assert!(validate_min_fee(1000000).is_ok());
}

#[test]
fn test_validate_min_fee_invalid() {
    use crate::validation::validate_min_fee;
    use crate::FeeContractError;
    assert_eq!(validate_min_fee(-1), Err(FeeContractError::InvalidConfig));
    assert_eq!(
        validate_min_fee(-1000),
        Err(FeeContractError::InvalidConfig)
    );
}
#[test]
#[should_panic(expected = "HostError: Error(Contract, #4)")]
fn test_collect_fee_zero_amount_panics() {
    let (env, _admin, client) = setup();
    let payer = Address::generate(&env);
    client.collect_fee(&payer, &0);
}

#[test]
#[should_panic(expected = "HostError: Error(Contract, #4)")]
fn test_collect_fee_negative_amount_panics() {
    let (env, _admin, client) = setup();
    let payer = Address::generate(&env);
    client.collect_fee(&payer, &-100);
}

#[test]
#[should_panic(expected = "HostError: Error(Contract, #1)")]
fn test_collect_fee_uninitialized_panics() {
    let env = Env::default();
    let contract_id = env.register(FeeContract, ());
    let client = FeeContractClient::new(&env, &contract_id);
    let payer = Address::generate(&env);
    client.collect_fee(&payer, &100);
}

#[test]
fn test_getters_return_defaults_when_uninitialized() {
    let env = Env::default();
    let contract_id = env.register(FeeContract, ());
    let client = FeeContractClient::new(&env, &contract_id);

    assert_eq!(client.get_fee_bps(), DEFAULT_FEE_BPS);
    assert_eq!(client.get_min_fee(), DEFAULT_MIN_FEE);
    assert_eq!(client.get_max_fee(), 1_000_000); // DEFAULT_MAX_FEE
}

#[test]
#[should_panic(expected = "HostError: Error(Contract, #4)")]
fn test_collect_fee_batch_zero_amount_panics() {
    let (env, _admin, client) = setup();
    let payer = Address::generate(&env);
    let amounts = soroban_sdk::vec![&env, 100, 0, 200];
    client.collect_fee_batch(&payer, &amounts);
}

// ── Storage-read optimization tests (issue #982) ─────────────────────────────
//
// These tests verify that collect_fee and collect_fee_batch produce identical
// results after the cached-config optimisation.  The optimisation cannot be
// directly unit-tested by counting instruction calls in soroban-sdk testutils,
// so we validate correctness instead: same pending fees, same escrow balance,
// same total collected, same events — proving the helper paths are equivalent.

#[cfg(test)]
mod storage_optimization_982 {
    use super::*;

    fn setup_with_min_fee(min_fee: i128) -> (Env, Address, Address, FeeContractClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = Address::generate(&env);
        let treasury = Address::generate(&env);
        let contract_id = env.register(FeeContract, ());
        let client = FeeContractClient::new(&env, &contract_id);
        client.initialize(&admin, &token, &treasury, &500u32, &1u64);
        if min_fee > 0 {
            client.set_min_fee(&admin, &min_fee);
        }
        (env, admin, token, client)
    }

    /// collect_fee with the cached config produces the correct pending-fees
    /// and escrow balance — same as before the optimisation.
    #[test]
    fn test_collect_fee_cached_config_correct_pending_and_balance() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        let amount: i128 = 10_000;
        let pending = client.collect_fee(&payer, &amount);

        // With no decay (last_active == 0, timestamp == 0) the full amount is collected.
        assert!(pending > 0, "pending fees must be > 0 after collect_fee");
        assert_eq!(
            client.get_escrow_balance(),
            pending,
            "escrow balance must equal pending fees"
        );
        assert_eq!(
            client.get_total_collected(),
            pending,
            "total collected must equal pending fees"
        );
    }

    /// collect_fee_batch with the cached config collects the correct total.
    #[test]
    fn test_collect_fee_batch_cached_config_correct_total() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        let mut amounts = soroban_sdk::Vec::new(&env);
        amounts.push_back(5_000i128);
        amounts.push_back(3_000i128);
        amounts.push_back(2_000i128);

        let result = client.collect_fee_batch(&payer, &amounts);

        // Total must equal sum of all amounts (no decay, zero last_active).
        assert_eq!(
            result.total_amount,
            10_000,
            "batch total must equal sum of inputs"
        );
        assert_eq!(result.batch_size, 3, "batch_size must match input length");
        assert_eq!(result.cycle, 1, "cycle must match initial cycle");
        assert_eq!(
            client.get_escrow_balance(),
            10_000,
            "escrow balance must reflect all batched amounts"
        );
        assert_eq!(
            client.get_total_collected(),
            10_000,
            "total collected must equal batched amount"
        );
    }

    /// Multiple sequential collect_fee calls accumulate correctly — ensures
    /// the cached config path does not cache stale state across calls.
    #[test]
    fn test_collect_fee_cached_config_accumulates_across_calls() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        client.collect_fee(&payer, &4_000);
        client.collect_fee(&payer, &6_000);

        assert_eq!(
            client.get_total_collected(),
            10_000,
            "two sequential collect_fee calls must accumulate total_collected"
        );
        assert_eq!(
            client.get_escrow_balance(),
            10_000,
            "escrow balance must reflect both collect_fee calls"
        );
    }

    /// Verify collect_fee rejects amounts below min_fee using the cached config.
    #[test]
    #[should_panic]
    fn test_collect_fee_cached_config_rejects_below_min_fee() {
        let (env, _admin, _token, client) = setup_with_min_fee(500);
        let payer = Address::generate(&env);

        // Amount 100 < min_fee 500 — must panic.
        client.collect_fee(&payer, &100);
    }

    /// Verify collect_fee_batch rejects any item below min_fee via cached config.
    #[test]
    #[should_panic]
    fn test_collect_fee_batch_cached_config_rejects_item_below_min_fee() {
        let (env, _admin, _token, client) = setup_with_min_fee(500);
        let payer = Address::generate(&env);

        let mut amounts = soroban_sdk::Vec::new(&env);
        amounts.push_back(1_000i128); // valid
        amounts.push_back(100i128);   // below min_fee — must panic

        client.collect_fee_batch(&payer, &amounts);
    }

    /// Verify events are still emitted correctly after the cached-config path.
    #[test]
    fn test_collect_fee_cached_config_emits_events() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        client.collect_fee(&payer, &8_000);

        // At least two events should be emitted: fee_collected + fee_escrowed.
        let events = env.events().all();
        assert!(
            events.len() >= 2,
            "collect_fee must emit at least fee_collected and fee_escrowed events"
        );
    }

    /// Empty batch must panic with the cached-config path as well.
    #[test]
    #[should_panic]
    fn test_collect_fee_batch_cached_config_rejects_empty_batch() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        let amounts = soroban_sdk::Vec::new(&env);
        client.collect_fee_batch(&payer, &amounts);
    }

    /// Verify cycle from cached config matches the initialised cycle value.
    #[test]
    fn test_collect_fee_cached_config_uses_correct_cycle() {
        let (env, _admin, _token, client) = setup_with_min_fee(0);
        let payer = Address::generate(&env);

        let result = client.collect_fee_batch(
            &payer,
            &{
                let mut v = soroban_sdk::Vec::new(&env);
                v.push_back(1_000i128);
                v
            },
        );

        assert_eq!(
            result.cycle, 1,
            "batch result cycle must match the initialised cycle (1)"
        );
    }
}
