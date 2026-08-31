/// Admin-only state mutation helpers (issue #984).
///
/// Extracted from `lib.rs` as part of the fee-manager module split.
/// Every function in this module requires admin authorization and applies
/// a single, focused state change.  The public interface of `FeeContract`
/// (i.e. the `#[contractimpl]` entrypoints in `lib.rs`) delegates directly
/// to these functions.
///
/// ## Responsibilities
/// - Contract initialization validation
/// - Lock / unlock the contract
/// - Update individual fee-config fields (fee_bps, treasury, min_fee, max_fee)
/// - Reset fee config to defaults
///
/// ## Non-responsibilities
/// - Fee *calculation* lives in `calc.rs`
/// - Storage layout / accessors live in `storage.rs`
/// - Auth guard primitives live in `auth.rs`
use soroban_sdk::{panic_with_error, Address, Env};

use crate::auth::require_admin;
use crate::events::{ConfigEvents, FeeEvents};
use crate::fee_validation::validate_fee_percentage_bounds;
use crate::storage::{
    read_locked, read_min_fee, write_fee_bps, write_locked, write_max_fee, write_min_fee,
    write_treasury, DEFAULT_FEE_BPS, DEFAULT_MIN_FEE,
};
use crate::validation::{validate_max_fee_or_panic, validate_min_fee_or_panic};
use crate::FeeContractError;

// ── Initialization guard ───────────────────────────────────────────────────

/// Validates fee configuration supplied at initialization time.
///
/// Panics with `InvalidConfig` if `initial_cycle == 0`, or delegates to
/// `validate_fee_percentage_bounds` for fee_bps range checks.
/// Called once from `FeeContract::initialize`.
pub fn validate_init_params(env: &Env, fee_bps: u32, initial_cycle: u64) {
    if initial_cycle == 0 {
        panic_with_error!(env, FeeContractError::InvalidConfig);
    }
    validate_fee_percentage_bounds(env, fee_bps);
}

// ── Lock / unlock ──────────────────────────────────────────────────────────

/// Lock the contract (admin only).  All fee-config mutations are rejected
/// while locked.
pub fn admin_lock(env: &Env, admin: &Address) {
    require_admin(env, admin);
    write_locked(env, true);
    FeeEvents::locked(env);
}

/// Unlock the contract (admin only).
pub fn admin_unlock(env: &Env, admin: &Address) {
    require_admin(env, admin);
    write_locked(env, false);
    FeeEvents::unlocked(env);
}

// ── Fee-config mutations ───────────────────────────────────────────────────

/// Update the fee basis points (admin only, contract must be unlocked).
pub fn admin_set_fee_bps(env: &Env, admin: &Address, fee_bps: u32) {
    require_admin(env, admin);
    require_unlocked(env);
    validate_fee_percentage_bounds(env, fee_bps);
    write_fee_bps(env, fee_bps);
    FeeEvents::fee_bps_updated(env, fee_bps);
}

/// Update the treasury address (admin only, contract must be unlocked).
pub fn admin_set_treasury(env: &Env, admin: &Address, treasury: &Address) {
    require_admin(env, admin);
    require_unlocked(env);
    write_treasury(env, treasury);
    FeeEvents::treasury_updated(env, treasury);
}

/// Update the minimum fee (admin only, contract must be unlocked).
pub fn admin_set_min_fee(env: &Env, admin: &Address, min_fee: i128) {
    require_admin(env, admin);
    require_unlocked(env);
    validate_min_fee_or_panic(env, min_fee);
    write_min_fee(env, min_fee);
    FeeEvents::min_fee_updated(env, min_fee);
}

/// Update the maximum fee (admin only, contract must be unlocked).
pub fn admin_set_max_fee(env: &Env, admin: &Address, max_fee: i128) {
    require_admin(env, admin);
    require_unlocked(env);
    let min_fee = read_min_fee(env);
    validate_max_fee_or_panic(env, max_fee, min_fee);
    write_max_fee(env, max_fee);
}

/// Reset fee_bps and min_fee to their defaults (admin only, contract must be
/// unlocked).
///
/// Defaults:
///   - `fee_bps`  → `DEFAULT_FEE_BPS`  (500 = 5%)
///   - `min_fee`  → `DEFAULT_MIN_FEE`  (0)
pub fn admin_reset_fee_config(env: &Env, admin: &Address) {
    admin.require_auth();
    require_admin(env, admin);
    require_unlocked(env);
    write_fee_bps(env, DEFAULT_FEE_BPS);
    write_min_fee(env, DEFAULT_MIN_FEE);
    ConfigEvents::fee_reset(env, admin);
}

// ── Internal guard ─────────────────────────────────────────────────────────

/// Panics with `Locked` if the contract is currently locked.
/// Callers outside this module (e.g. `lib.rs`) use `FeeContract::require_unlocked`
/// which delegates here.
pub fn require_unlocked(env: &Env) {
    if read_locked(env) {
        panic_with_error!(env, FeeContractError::Locked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Address, Env};
    use crate::{FeeContract, FeeContractClient};
    use crate::storage::{DEFAULT_FEE_BPS, DEFAULT_MIN_FEE};

    fn setup() -> (Env, Address, FeeContractClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let token = Address::generate(&env);
        let treasury = Address::generate(&env);
        let cid = env.register(FeeContract, ());
        let client = FeeContractClient::new(&env, &cid);
        client.initialize(&admin, &token, &treasury, &500u32, &1u64);
        (env, admin, client)
    }

    #[test]
    fn test_validate_init_params_zero_cycle_panics() {
        let env = Env::default();
        let result = std::panic::catch_unwind(|| {
            validate_init_params(&env, 500, 0);
        });
        assert!(result.is_err(), "zero initial_cycle must panic");
    }

    #[test]
    fn test_validate_init_params_valid() {
        let env = Env::default();
        // Should not panic
        validate_init_params(&env, 500, 1);
    }

    #[test]
    fn test_admin_lock_and_unlock() {
        let (_, admin, client) = setup();
        client.lock(&admin);
        assert!(client.is_locked(), "contract must be locked after admin_lock");
        client.unlock(&admin);
        assert!(!client.is_locked(), "contract must be unlocked after admin_unlock");
    }

    #[test]
    fn test_admin_set_fee_bps_updates_value() {
        let (_, admin, client) = setup();
        client.set_fee_bps(&admin, &300u32);
        assert_eq!(client.get_fee_bps(), 300);
    }

    #[test]
    #[should_panic]
    fn test_admin_set_fee_bps_zero_panics() {
        let (_, admin, client) = setup();
        client.set_fee_bps(&admin, &0u32);
    }

    #[test]
    fn test_admin_set_min_fee_updates_value() {
        let (_, admin, client) = setup();
        client.set_min_fee(&admin, &100i128);
        assert_eq!(client.get_min_fee(), 100);
    }

    #[test]
    fn test_admin_reset_fee_config_restores_defaults() {
        let (_, admin, client) = setup();
        client.set_fee_bps(&admin, &1000u32);
        client.set_min_fee(&admin, &200i128);

        client.reset_fee_config(&admin);

        assert_eq!(client.get_fee_bps(), DEFAULT_FEE_BPS);
        assert_eq!(client.get_min_fee(), DEFAULT_MIN_FEE);
    }

    #[test]
    #[should_panic]
    fn test_admin_set_fee_bps_while_locked_panics() {
        let (_, admin, client) = setup();
        client.lock(&admin);
        client.set_fee_bps(&admin, &300u32);
    }

    #[test]
    #[should_panic]
    fn test_admin_set_treasury_while_locked_panics() {
        let (env, admin, client) = setup();
        client.lock(&admin);
        let new_treasury = Address::generate(&env);
        client.set_treasury(&admin, &new_treasury);
    }
}
