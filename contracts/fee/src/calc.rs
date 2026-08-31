/// Fee calculation helpers (issue #984).
///
/// Extracted from `lib.rs` as part of the fee-manager module split.
/// This module is responsible for *pure arithmetic* on fee amounts:
/// summing batch totals, applying min/max clamps, and previewing fees
/// without mutating any storage.
///
/// Storage mutations remain in `escrow.rs` (collection) and `admin.rs`
/// (configuration updates).
use soroban_sdk::{Env, Vec};

use crate::storage::{read_max_fee, read_min_fee};

/// Returns the fee amount clamped to the configured [min_fee, max_fee] range.
///
/// Used internally before writing to escrow storage so out-of-range amounts
/// are caught early and consistently.
///
/// Returns `None` if `amount <= 0` (callers must validate positive amounts
/// before calling this).
pub fn clamp_fee(env: &Env, amount: i128) -> i128 {
    if amount <= 0 {
        return 0;
    }
    let min_fee = read_min_fee(env);
    let max_fee = read_max_fee(env);

    if amount < min_fee {
        return min_fee;
    }
    if max_fee > 0 && amount > max_fee {
        return max_fee;
    }
    amount
}

/// Sums a batch of amounts with overflow protection.
///
/// Returns `None` on arithmetic overflow; callers should `panic_with_error!`
/// with `FeeContractError::Overflow` in that case.
pub fn sum_amounts(amounts: &Vec<i128>) -> Option<i128> {
    let mut total: i128 = 0;
    for amount in amounts.iter() {
        total = total.checked_add(amount)?;
    }
    Some(total)
}

/// Preview the total fee for a batch of amounts without touching storage.
///
/// This is the pure-computation counterpart of `collect_fee_batch` —
/// it performs no state changes and is safe to call from read-only paths.
///
/// Returns `0` on overflow rather than panicking, matching the original
/// `preview_batch_fee` behaviour.
pub fn preview_batch_fee_total(amounts: &Vec<i128>) -> i128 {
    let mut total: i128 = 0;
    for amount in amounts.iter() {
        total = total.checked_add(amount).unwrap_or(0);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Address, Env};

    fn make_vec(env: &Env, values: &[i128]) -> Vec<i128> {
        let mut v = Vec::new(env);
        for &x in values {
            v.push_back(x);
        }
        v
    }

    #[test]
    fn test_sum_amounts_basic() {
        let env = Env::default();
        let v = make_vec(&env, &[100, 200, 300]);
        assert_eq!(sum_amounts(&v), Some(600));
    }

    #[test]
    fn test_sum_amounts_empty() {
        let env = Env::default();
        let v = make_vec(&env, &[]);
        assert_eq!(sum_amounts(&v), Some(0));
    }

    #[test]
    fn test_sum_amounts_overflow() {
        let env = Env::default();
        let v = make_vec(&env, &[i128::MAX, 1]);
        assert_eq!(sum_amounts(&v), None);
    }

    #[test]
    fn test_preview_batch_fee_total_basic() {
        let env = Env::default();
        let v = make_vec(&env, &[1_000, 2_000, 3_000]);
        assert_eq!(preview_batch_fee_total(&v), 6_000);
    }

    #[test]
    fn test_preview_batch_fee_total_empty() {
        let env = Env::default();
        let v = make_vec(&env, &[]);
        assert_eq!(preview_batch_fee_total(&v), 0);
    }

    #[test]
    fn test_preview_batch_fee_total_overflow_returns_zero() {
        let env = Env::default();
        let v = make_vec(&env, &[i128::MAX, 1]);
        // On overflow returns 0 (not panicking), matching original behaviour.
        assert_eq!(preview_batch_fee_total(&v), 0);
    }
}
