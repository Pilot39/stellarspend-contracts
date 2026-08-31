use shared::utils::validate_amount as validate_non_negative_amount;
use soroban_sdk::{panic_with_error, token, Address, Env, Vec};

use crate::storage::{
    add_batch_call, add_escrow_balance, add_pending_fees, add_total_collected, add_total_released,
    clear_pending_fees, read_current_cycle, read_min_fee, read_pending_fees, read_token,
    read_treasury, sub_escrow_balance, BatchFeeResult, FeeConfig,
};
use crate::FeeContractError;

fn require_positive_amount(env: &Env, amount: i128) {
    if validate_non_negative_amount(amount).is_err() || amount == 0 {
        panic_with_error!(env, FeeContractError::InvalidAmount);
    }
}

// ─── Original helpers (kept for internal callers that do not hold a cached config) ───

pub fn collect_to_escrow(env: &Env, payer: &Address, amount: i128) -> i128 {
    require_positive_amount(env, amount);
    let min_fee = read_min_fee(env);
    if amount < min_fee {
        panic_with_error!(env, FeeContractError::InvalidAmount);
    }

    let token_id = read_token(env);
    let token_client = token::Client::new(env, &token_id);
    let contract_address = env.current_contract_address();
    token_client.transfer(payer, &contract_address, &amount);

    let cycle = read_current_cycle(env);
    let pending = add_pending_fees(env, cycle, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_escrow_balance(env, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_total_collected(env, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));

    pending
}

pub fn collect_batch_to_escrow(env: &Env, payer: &Address, amounts: &Vec<i128>) -> BatchFeeResult {
    let mut total_amount: i128 = 0;
    let min_fee = read_min_fee(env);

    for amount in amounts.iter() {
        require_positive_amount(env, amount);
        if amount < min_fee {
            panic_with_error!(env, FeeContractError::InvalidAmount);
        }
        total_amount = total_amount
            .checked_add(amount)
            .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    }

    let token_id = read_token(env);
    let token_client = token::Client::new(env, &token_id);
    let contract_address = env.current_contract_address();
    token_client.transfer(payer, &contract_address, &total_amount);

    let cycle = read_current_cycle(env);
    let pending_fees = add_pending_fees(env, cycle, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_escrow_balance(env, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_total_collected(env, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_batch_call(env).unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));

    BatchFeeResult {
        batch_size: amounts.len(),
        total_amount,
        cycle,
        pending_fees,
    }
}

// ─── Optimised helpers (issue #982) — accept a pre-read FeeConfig ─────────────
//
// Callers that already hold a `FeeConfig` (loaded once at the top of an
// entrypoint) should call these variants instead of the originals above.
// This eliminates 2-3 extra `FeeConfig` reads per entrypoint invocation:
//
//   collect_fee      : was 3 reads (read_last_active + 3× FeeConfig)
//                    : now 1 FeeConfig read at entrypoint, 0 inside helper
//
//   collect_fee_batch: was 3+ reads per item (read_min_fee per item + cycle + token)
//                    : now 1 FeeConfig read at entrypoint, 0 inside helper
//
// Soroban charges per-entry storage I/O; reducing repeated instance reads
// directly lowers the instruction cost of every fee collection call.

/// Like `collect_to_escrow` but uses a pre-read `FeeConfig` to avoid
/// re-reading `min_fee`, `token`, and `current_cycle` from instance storage.
///
/// # Storage reads saved
/// 2 fewer `FeeConfig` reads compared to calling `collect_to_escrow`.
pub fn collect_to_escrow_with_config(
    env: &Env,
    payer: &Address,
    amount: i128,
    config: &FeeConfig,
) -> i128 {
    require_positive_amount(env, amount);
    if amount < config.min_fee {
        panic_with_error!(env, FeeContractError::InvalidAmount);
    }

    // Use pre-read token and cycle from the cached config.
    let token_client = token::Client::new(env, &config.token);
    let contract_address = env.current_contract_address();
    token_client.transfer(payer, &contract_address, &amount);

    let cycle = config.current_cycle;
    let pending = add_pending_fees(env, cycle, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_escrow_balance(env, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_total_collected(env, amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));

    pending
}

/// Like `collect_batch_to_escrow` but uses a pre-read `FeeConfig` to avoid
/// re-reading `min_fee`, `token`, and `current_cycle` from instance storage.
///
/// # Storage reads saved
/// 2 fewer `FeeConfig` reads compared to calling `collect_batch_to_escrow`.
pub fn collect_batch_to_escrow_with_config(
    env: &Env,
    payer: &Address,
    amounts: &Vec<i128>,
    config: &FeeConfig,
) -> BatchFeeResult {
    let mut total_amount: i128 = 0;

    // Validate using the cached min_fee — no extra storage read.
    for amount in amounts.iter() {
        require_positive_amount(env, amount);
        if amount < config.min_fee {
            panic_with_error!(env, FeeContractError::InvalidAmount);
        }
        total_amount = total_amount
            .checked_add(amount)
            .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    }

    // Use pre-read token from config.
    let token_client = token::Client::new(env, &config.token);
    let contract_address = env.current_contract_address();
    token_client.transfer(payer, &contract_address, &total_amount);

    // Use pre-read cycle from config.
    let cycle = config.current_cycle;
    let pending_fees = add_pending_fees(env, cycle, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_escrow_balance(env, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_total_collected(env, total_amount)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    add_batch_call(env).unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));

    BatchFeeResult {
        batch_size: amounts.len(),
        total_amount,
        cycle,
        pending_fees,
    }
}

// ─── Original release/rollover helpers (unchanged) ────────────────────────────

pub fn release_cycle_fees(env: &Env, cycle: u64) -> i128 {
    let pending = read_pending_fees(env, cycle);
    if pending <= 0 {
        panic_with_error!(env, FeeContractError::NoPendingFees);
    }

    let token_id = read_token(env);
    let treasury = read_treasury(env);
    let token_client = token::Client::new(env, &token_id);
    let contract_address = env.current_contract_address();
    token_client.transfer(&contract_address, &treasury, &pending);

    clear_pending_fees(env, cycle);
    sub_escrow_balance(env, pending)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::InsufficientEscrow));
    add_total_released(env, pending)
        .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));

    pending
}

pub fn rollover_cycle_fees(env: &Env, from_cycle: u64, to_cycle: u64) -> i128 {
    let pending = read_pending_fees(env, from_cycle);
    if pending > 0 {
        add_pending_fees(env, to_cycle, pending)
            .unwrap_or_else(|| panic_with_error!(env, FeeContractError::Overflow));
    }
    clear_pending_fees(env, from_cycle);
    pending
}
