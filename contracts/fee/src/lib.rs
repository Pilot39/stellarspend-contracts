/// Fee-manager contract entrypoints (issue #984).
///
/// `lib.rs` is now limited to:
///   - Module declarations
///   - The `FeeContractError` enum
///   - The `#[contract]` / `#[contractimpl]` wiring
///
/// All business logic has been extracted into focused submodules:
///   - `calc.rs`    — pure fee arithmetic (summing, clamping, previewing)
///   - `admin.rs`   — admin-only config mutations (lock/unlock, set_fee_bps, …)
///   - `escrow.rs`  — escrow collection and release
///   - `decay.rs`   — time-based fee decay
///   - `storage.rs` — consolidated storage layout (FeeConfig, FeeStats)
///   - `auth.rs`    — admin authentication guard
///   - `events.rs`  — event emission helpers
///   - `validation.rs` — field-level input validation
///   - `fee_validation.rs` — fee percentage bound validation
///   - `reconciliation.rs` — fee reconciliation logic
///   - `utils.rs`   — shared utilities
#![no_std]

extern crate alloc;

pub mod admin;
pub mod calc;
mod auth;
mod decay;
mod escrow;
mod events;
mod fee_validation;
mod reconciliation;
mod storage;
mod utils;
mod validation;

#[cfg(test)]
mod test;

use soroban_sdk::{contract, contractimpl, panic_with_error, Address, Env, Vec};

use crate::admin::{
    admin_lock, admin_reset_fee_config, admin_set_fee_bps, admin_set_max_fee, admin_set_min_fee,
    admin_set_treasury, admin_unlock, require_unlocked, validate_init_params,
};
use crate::auth::require_admin;
use crate::calc::preview_batch_fee_total;
use crate::decay::calculate_fee_decay;
use crate::escrow::{
    collect_batch_to_escrow_with_config, collect_to_escrow_with_config, release_cycle_fees,
    rollover_cycle_fees,
};
use crate::events::FeeEvents;
use crate::reconciliation::reconcile;
pub use crate::reconciliation::ReconciliationResult;
use crate::storage::{
    has_admin, read_current_cycle, read_escrow_balance, read_fee_bps, read_fee_config,
    read_last_active, read_locked, read_max_fee, read_min_fee, read_pending_fees, read_token,
    read_total_batch_calls, read_total_collected, read_total_released, read_treasury,
    write_current_cycle, write_last_active, FeeConfig, FeeStats, DEFAULT_MAX_FEE, DEFAULT_MIN_FEE,
};
pub use crate::storage::{BatchFeeResult, DataKey, MAX_BATCH_SIZE, MAX_FEE_BPS};
use crate::validation::validate_amount_positive_or_panic;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum FeeContractError {
    NotInitialized = 1,
    Unauthorized = 2,
    Locked = 3,
    InvalidAmount = 4,
    EmptyBatch = 5,
    BatchTooLarge = 6,
    Overflow = 7,
    InsufficientEscrow = 8,
    InvalidCycle = 9,
    InvalidConfig = 10,
    NoPendingFees = 11,
    InvalidTier = 12,
}

impl From<FeeContractError> for soroban_sdk::Error {
    fn from(value: FeeContractError) -> Self {
        soroban_sdk::Error::from_contract_error(value as u32)
    }
}

#[contract]
pub struct FeeContract;

#[contractimpl]
impl FeeContract {
    // ── Initialization ─────────────────────────────────────────────────────

    /// Full initialization with explicit parameters.
    pub fn initialize(
        env: Env,
        admin: Address,
        token: Address,
        treasury: Address,
        fee_bps: u32,
        initial_cycle: u64,
    ) {
        if has_admin(&env) {
            panic!("Contract already initialized");
        }
        // Delegate validation to admin module (issue #984).
        validate_init_params(&env, fee_bps, initial_cycle);

        let config = FeeConfig {
            admin,
            token,
            treasury,
            fee_bps,
            min_fee: DEFAULT_MIN_FEE,
            max_fee: DEFAULT_MAX_FEE,
            is_locked: false,
            current_cycle: initial_cycle,
        };
        env.storage().instance().set(&DataKey::FeeConfig, &config);

        let stats = FeeStats {
            escrow_balance: 0,
            total_collected: 0,
            total_released: 0,
            total_batch_calls: 0,
        };
        env.storage().instance().set(&DataKey::FeeStats, &stats);
    }

    /// Convenience initializer with default fee (3%) and cycle 1.
    pub fn init(env: Env, admin: Address, token: Address, treasury: Address) {
        Self::initialize(env, admin, token, treasury, 300, 1);
    }

    // ── Fee collection ─────────────────────────────────────────────────────

    pub fn collect_fee(env: Env, payer: Address, amount: i128) -> i128 {
        Self::require_initialized(&env);
        payer.require_auth();
        validate_amount_positive_or_panic(&env, amount);

        let config = read_fee_config(&env); // single read (#982)
        let last_active = read_last_active(&env, &payer);
        let current_time = env.ledger().timestamp();
        let decayed_amount = calculate_fee_decay(&env, amount, last_active, current_time);
        let pending = collect_to_escrow_with_config(&env, &payer, decayed_amount, &config);
        write_last_active(&env, &payer, current_time);

        FeeEvents::fee_collected(&env, &payer, amount);
        FeeEvents::fee_escrowed(&env, &payer, decayed_amount, config.current_cycle);
        pending
    }

    pub fn collect_fee_batch(env: Env, payer: Address, amounts: Vec<i128>) -> BatchFeeResult {
        Self::require_initialized(&env);
        payer.require_auth();

        let batch_size = amounts.len();
        if batch_size == 0 {
            panic_with_error!(&env, FeeContractError::EmptyBatch);
        }
        if batch_size > MAX_BATCH_SIZE {
            panic_with_error!(&env, FeeContractError::BatchTooLarge);
        }

        let config = read_fee_config(&env); // single read (#982)
        let last_active = read_last_active(&env, &payer);
        let current_time = env.ledger().timestamp();

        let mut decayed_amounts = Vec::new(&env);
        let mut total_original_amount: i128 = 0;
        for amount in amounts.iter() {
            validate_amount_positive_or_panic(&env, amount);
            total_original_amount = total_original_amount
                .checked_add(amount)
                .unwrap_or_else(|| panic_with_error!(&env, FeeContractError::Overflow));
            decayed_amounts.push_back(calculate_fee_decay(&env, amount, last_active, current_time));
        }

        let result = collect_batch_to_escrow_with_config(&env, &payer, &decayed_amounts, &config);
        write_last_active(&env, &payer, current_time);

        FeeEvents::fee_collected(&env, &payer, total_original_amount);
        FeeEvents::fee_batched(&env, &payer, result.total_amount, result.batch_size, result.cycle);
        result
    }

    // ── Activity ───────────────────────────────────────────────────────────

    pub fn update_activity(env: Env, user: Address) {
        Self::require_initialized(&env);
        user.require_auth();
        write_last_active(&env, &user, env.ledger().timestamp());
    }

    pub fn get_last_active(env: Env, user: Address) -> u64 {
        Self::require_initialized(&env);
        read_last_active(&env, &user)
    }

    // ── Admin: cycle management ────────────────────────────────────────────

    pub fn release_fees(env: Env, _admin: Address, cycle: u64) -> i128 {
        require_admin(&env, &_admin);
        let released = release_cycle_fees(&env, cycle);
        FeeEvents::fee_released(&env, cycle, released, &read_treasury(&env));
        released
    }

    pub fn rollover_fees(env: Env, _admin: Address, next_cycle: u64) -> i128 {
        require_admin(&env, &_admin);
        let current_cycle = read_current_cycle(&env);
        if next_cycle <= current_cycle {
            panic_with_error!(&env, FeeContractError::InvalidCycle);
        }
        let rolled = rollover_cycle_fees(&env, current_cycle, next_cycle);
        write_current_cycle(&env, next_cycle);
        FeeEvents::fee_rolled(&env, current_cycle, next_cycle, rolled);
        rolled
    }

    // ── Admin: config mutations (delegated to admin.rs — issue #984) ───────

    pub fn lock(env: Env, _admin: Address) {
        admin_lock(&env, &_admin);
    }

    pub fn unlock(env: Env, _admin: Address) {
        admin_unlock(&env, &_admin);
    }

    pub fn set_fee_bps(env: Env, _admin: Address, fee_bps: u32) {
        admin_set_fee_bps(&env, &_admin, fee_bps);
    }

    pub fn set_treasury(env: Env, _admin: Address, treasury: Address) {
        admin_set_treasury(&env, &_admin, &treasury);
    }

    pub fn set_min_fee(env: Env, _admin: Address, min_fee: i128) {
        admin_set_min_fee(&env, &_admin, min_fee);
    }

    pub fn set_max_fee(env: Env, _admin: Address, max_fee: i128) {
        admin_set_max_fee(&env, &_admin, max_fee);
    }

    pub fn reset_fee_config(env: Env, admin: Address) {
        admin_reset_fee_config(&env, &admin);
    }

    // ── Read-only queries ──────────────────────────────────────────────────

    pub fn get_admin(env: Env) -> Address {
        Self::require_initialized(&env);
        crate::storage::read_admin(&env)
    }

    pub fn get_token(env: Env) -> Address {
        Self::require_initialized(&env);
        read_token(&env)
    }

    pub fn get_treasury(env: Env) -> Address {
        Self::require_initialized(&env);
        read_treasury(&env)
    }

    pub fn get_fee_bps(env: Env) -> u32 {
        read_fee_bps(&env)
    }

    pub fn get_min_fee(env: Env) -> i128 {
        read_min_fee(&env)
    }

    pub fn get_max_fee(env: Env) -> i128 {
        read_max_fee(&env)
    }

    pub fn is_locked(env: Env) -> bool {
        Self::require_initialized(&env);
        read_locked(&env)
    }

    pub fn get_current_cycle(env: Env) -> u64 {
        Self::require_initialized(&env);
        read_current_cycle(&env)
    }

    pub fn get_escrow_balance(env: Env) -> i128 {
        Self::require_initialized(&env);
        read_escrow_balance(&env)
    }

    pub fn get_fee_balance(env: Env) -> i128 {
        read_escrow_balance(&env)
    }

    pub fn get_pending_fees(env: Env, cycle: u64) -> i128 {
        Self::require_initialized(&env);
        read_pending_fees(&env, cycle)
    }

    pub fn get_total_collected(env: Env) -> i128 {
        Self::require_initialized(&env);
        read_total_collected(&env)
    }

    pub fn get_total_released(env: Env) -> i128 {
        Self::require_initialized(&env);
        read_total_released(&env)
    }

    pub fn get_total_batch_calls(env: Env) -> u64 {
        Self::require_initialized(&env);
        read_total_batch_calls(&env)
    }

    // ── Pure calculation (delegated to calc.rs — issue #984) ──────────────

    pub fn preview_batch_fee(env: Env, _payer: Address, amounts: Vec<i128>) -> i128 {
        preview_batch_fee_total(&amounts)
    }

    // ── Private guards ─────────────────────────────────────────────────────

    fn require_unlocked(env: &Env) {
        require_unlocked(env);
    }

    fn require_initialized(env: &Env) {
        if !has_admin(env) {
            panic!("Contract not initialized");
        }
    }

    fn require_admin(env: &Env, admin: &Address) {
        require_admin(env, admin);
    }
}
