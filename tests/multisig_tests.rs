use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, Events as _},
    Address, Env, Symbol, TryFromVal, Vec,
};

#[path = "../contracts/transactions.rs"]
mod transactions;

use transactions::{TransactionsContract, TransactionsContractClient};

fn setup_test_contract() -> (Env, Address, TransactionsContractClient<'static>) {
    let env = Env::default();
    env.mock_all_auths();

    let contract_id = env.register(TransactionsContract, ());
    let client = TransactionsContractClient::new(&env, &contract_id);

    let admin = Address::generate(&env);
    client.initialize(&admin);

    (env, admin, client)
}

fn configure_multisig(
    env: &Env,
    client: &TransactionsContractClient<'static>,
    admin: &Address,
    threshold: u32,
) -> (Address, Address, Address) {
    let signer_1 = Address::generate(env);
    let signer_2 = Address::generate(env);
    let signer_3 = Address::generate(env);

    let mut signers: Vec<Address> = Vec::new(env);
    signers.push_back(signer_1.clone());
    signers.push_back(signer_2.clone());
    signers.push_back(signer_3.clone());

    client.set_signers(admin, &signers, &threshold);
    client.set_high_value_threshold(admin, &100);

    (signer_1, signer_2, signer_3)
}

#[test]
fn test_set_signers_and_threshold_works() {
    let (env, admin, client) = setup_test_contract();

    let signer_1 = Address::generate(&env);
    let signer_2 = Address::generate(&env);

    let mut signers: Vec<Address> = Vec::new(&env);
    signers.push_back(signer_1.clone());
    signers.push_back(signer_2.clone());

    client.set_signers(&admin, &signers, &2);

    let configured = client.get_signers();
    assert_eq!(configured.len(), 2);
    assert_eq!(configured.get(0), Some(signer_1));
    assert_eq!(configured.get(1), Some(signer_2));
    assert_eq!(client.get_threshold(), 2);
}

#[test]
#[should_panic]
fn test_set_signers_admin_only() {
    let (env, admin, client) = setup_test_contract();

    let signer_1 = Address::generate(&env);
    let signer_2 = Address::generate(&env);

    let mut signers: Vec<Address> = Vec::new(&env);
    signers.push_back(signer_1);
    signers.push_back(signer_2);

    let unauthorized = Address::generate(&env);

    // Admin config works first, then unauthorized update is rejected.
    client.set_signers(&admin, &signers, &2);
    client.set_signers(&unauthorized, &signers, &1);
}

#[test]
#[should_panic]
fn test_invalid_threshold_zero_rejected() {
    let (env, admin, client) = setup_test_contract();

    let signer_1 = Address::generate(&env);

    let mut signers: Vec<Address> = Vec::new(&env);
    signers.push_back(signer_1);

    client.set_signers(&admin, &signers, &0);
}

#[test]
#[should_panic]
fn test_invalid_threshold_above_signers_rejected() {
    let (env, admin, client) = setup_test_contract();

    let signer_1 = Address::generate(&env);
    let signer_2 = Address::generate(&env);

    let mut signers: Vec<Address> = Vec::new(&env);
    signers.push_back(signer_1);
    signers.push_back(signer_2);

    client.set_signers(&admin, &signers, &3);
}

#[test]
#[should_panic]
fn test_duplicate_signers_rejected() {
    let (env, admin, client) = setup_test_contract();

    let signer = Address::generate(&env);

    let mut signers: Vec<Address> = Vec::new(&env);
    signers.push_back(signer.clone());
    signers.push_back(signer);

    client.set_signers(&admin, &signers, &1);
}

#[test]
fn test_low_value_executes_immediately_no_pending() {
    let (env, admin, client) = setup_test_contract();

    configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let pending_id = client.submit_transaction(&from, &to, &50, &symbol_short!("pay"), &asset);

    assert_eq!(pending_id, None);
    assert_eq!(client.get_balance(&from), 950);
    assert_eq!(client.get_balance(&to), 50);
}

#[test]
fn test_high_value_creates_pending_record() {
    let (env, admin, client) = setup_test_contract();

    configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);

    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let pending_id = client.submit_transaction(&from, &to, &100, &symbol_short!("pay"), &asset);
    let tx_id = pending_id.expect("expected pending tx id");

    let pending = client.get_pending_tx(&tx_id).expect("missing pending tx");
    assert_eq!(pending.id, tx_id);
    assert_eq!(pending.amount, 100);
    assert_eq!(pending.from, from);
    assert_eq!(pending.to, to);
    assert_eq!(pending.executed, false);

    // No balance movement before approvals reach threshold.
    assert_eq!(client.get_balance(&pending.from), 1_000);
    assert_eq!(client.get_balance(&pending.to), 0);
}

#[test]
#[should_panic]
fn test_unauthorized_approver_rejected() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, _signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    // Signer 1 is valid; this outsider is not.
    let outsider = Address::generate(&env);
    assert_ne!(outsider, signer_1);
    client.approve(&tx_id, &outsider);
}

#[test]
fn test_signer_can_approve_once_and_approval_persists() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);

    assert_eq!(client.get_approval_count(&tx_id), 1);
    assert!(client.has_approved(&tx_id, &signer_1));
    assert!(!client.has_approved(&tx_id, &signer_2));

    let pending = client.get_pending_tx(&tx_id).expect("missing pending tx");
    assert_eq!(pending.executed, false);
}

#[test]
#[should_panic]
fn test_duplicate_approval_rejected() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, _signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);
    client.approve(&tx_id, &signer_1);
}

#[test]
fn test_does_not_execute_before_threshold() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, _signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);

    let pending = client.get_pending_tx(&tx_id).expect("missing pending tx");
    assert_eq!(pending.executed, false);
    assert_eq!(client.get_balance(&from), 1_000);
    assert_eq!(client.get_balance(&to), 0);
}

#[test]
fn test_executes_exactly_at_threshold_and_changes_state_once() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);
    assert_eq!(client.get_balance(&from), 1_000);
    assert_eq!(client.get_balance(&to), 0);

    client.approve(&tx_id, &signer_2);

    let pending = client.get_pending_tx(&tx_id).expect("missing pending tx");
    assert_eq!(pending.executed, true);
    assert_eq!(client.get_approval_count(&tx_id), 2);
    assert_eq!(client.get_balance(&from), 700);
    assert_eq!(client.get_balance(&to), 300);
}

#[test]
#[should_panic]
fn test_cannot_execute_twice() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, signer_2, signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);
    client.approve(&tx_id, &signer_2);

    // Already executed at threshold; later approvals are rejected.
    client.approve(&tx_id, &signer_3);
}

#[test]
#[should_panic]
fn test_approving_nonexistent_tx_fails() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, _signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    client.approve(&999, &signer_1);
}

#[test]
fn test_emits_approval_and_execution_events() {
    let (env, admin, client) = setup_test_contract();

    let (signer_1, signer_2, _signer_3) = configure_multisig(&env, &client, &admin, 2);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let asset: Option<Address> = None;
    let tx_id = client
        .submit_transaction(&from, &to, &300, &symbol_short!("pay"), &asset)
        .expect("expected pending tx id");

    client.approve(&tx_id, &signer_1);
    client.approve(&tx_id, &signer_2);

    let events = env.events().all();
    let approve_sym = symbol_short!("approve");
    let record_sym = symbol_short!("record");
    let executed_sym = symbol_short!("executed");

    let approval_events = events
        .iter()
        .filter(|event| {
            let has_approve = event.1.iter().any(|topic| {
                Symbol::try_from_val(&env, &topic)
                    .map(|sym| sym == approve_sym)
                    .unwrap_or(false)
            });
            let has_record = event.1.iter().any(|topic| {
                Symbol::try_from_val(&env, &topic)
                    .map(|sym| sym == record_sym)
                    .unwrap_or(false)
            });
            has_approve && has_record
        })
        .count();

    let execution_events = events
        .iter()
        .filter(|event| {
            event.1.iter().any(|topic| {
                Symbol::try_from_val(&env, &topic)
                    .map(|sym| sym == executed_sym)
                    .unwrap_or(false)
            })
        })
        .count();

    assert!(approval_events >= 1);
    assert_eq!(execution_events, 1);
}

#[test]
#[should_panic]
fn test_set_high_value_threshold_admin_only() {
    let (env, admin, client) = setup_test_contract();

    let unauthorized = Address::generate(&env);
    client.set_high_value_threshold(&admin, &100);
    client.set_high_value_threshold(&unauthorized, &200);
}

// ══════════════════════════════════════════════════════════════════════════════
// Issue #983 — Threshold / quorum boundary and duplicate-signer coverage
// ══════════════════════════════════════════════════════════════════════════════
//
// The existing tests covered:
//   • threshold above signer count → panic
//   • threshold = 0 → panic
//   • duplicate signers in the list → panic
//   • basic set/get round-trip
//
// The following tests close the remaining gaps identified in #983:
//   T1  zero signers (empty Vec)  → must panic
//   T2  single signer, threshold 1 → works and executes at threshold
//   T3  threshold == exact signer count → accepted, executes only at N approvals
//   T4  threshold > signer count (boundary: N+1) → panic
//   T5  two duplicate signers among many → panic
//   T6  all signers identical → panic
//   T7  exact-threshold execution does not fire before the final approval
//   T8  over-threshold attempt after execution → panic (AlreadyExecuted)
//   T9  set_signers with threshold == 1 out of 5 → executes on first approval
//   T10 replacing signers and threshold after a pending tx has been created
//       does not affect the pending tx's execution count requirement

// ── helpers ──────────────────────────────────────────────────────────────────

/// Configure N distinct signers all requiring threshold `t`.
fn signers_n(env: &Env, client: &TransactionsContractClient, admin: &Address, n: u32, t: u32) -> alloc::vec::Vec<Address> {
    let mut v: Vec<Address> = Vec::new(env);
    let mut out = alloc::vec::Vec::new();
    for _ in 0..n {
        let s = Address::generate(env);
        v.push_back(s.clone());
        out.push(s);
    }
    client.set_signers(admin, &v, &t);
    client.set_high_value_threshold(admin, &1); // every tx is high-value
    out
}

extern crate alloc;

// T1 — zero signers (empty Vec) must be rejected
#[test]
#[should_panic]
fn test_threshold_t1_zero_signers_rejected() {
    let (env, admin, client) = setup_test_contract();
    let empty: Vec<Address> = Vec::new(&env);
    // threshold=1 with 0 signers must panic with InvalidThreshold
    client.set_signers(&admin, &empty, &1);
}

// T2 — single signer with threshold 1: valid config, high-value tx executes
//       after exactly one approval
#[test]
fn test_threshold_t2_single_signer_threshold_one() {
    let (env, admin, client) = setup_test_contract();
    let only = Address::generate(&env);
    let mut v: Vec<Address> = Vec::new(&env);
    v.push_back(only.clone());
    client.set_signers(&admin, &v, &1);
    client.set_high_value_threshold(&admin, &1);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let tx_id = client
        .submit_transaction(&from, &to, &500, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // one approval = threshold reached → should execute
    client.approve(&tx_id, &only);

    let pending = client.get_pending_tx(&tx_id).expect("missing tx");
    assert!(pending.executed, "tx must be executed after the sole signer approves");
    assert_eq!(client.get_balance(&from), 500);
    assert_eq!(client.get_balance(&to), 500);
}

// T3 — threshold exactly equals signer count (N-of-N):
//       tx executes only when ALL signers have approved
#[test]
fn test_threshold_t3_exact_threshold_n_of_n() {
    let (env, admin, client) = setup_test_contract();
    let signers = signers_n(&env, &client, &admin, 3, 3); // 3-of-3

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &900);

    let tx_id = client
        .submit_transaction(&from, &to, &900, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // first two approvals must NOT execute
    client.approve(&tx_id, &signers[0]);
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed, "must not execute after 1/3");

    client.approve(&tx_id, &signers[1]);
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed, "must not execute after 2/3");

    // third approval reaches threshold → execute
    client.approve(&tx_id, &signers[2]);
    assert!(client.get_pending_tx(&tx_id).unwrap().executed, "must execute after 3/3");
    assert_eq!(client.get_balance(&from), 0);
    assert_eq!(client.get_balance(&to), 900);
}

// T4 — threshold = N + 1 (one more than signer count) must be rejected
#[test]
#[should_panic]
fn test_threshold_t4_threshold_above_count_boundary() {
    let (env, admin, client) = setup_test_contract();
    let s1 = Address::generate(&env);
    let s2 = Address::generate(&env);
    let mut v: Vec<Address> = Vec::new(&env);
    v.push_back(s1);
    v.push_back(s2);
    // threshold 3 with 2 signers → InvalidThreshold
    client.set_signers(&admin, &v, &3);
}

// T5 — two duplicates among a larger list must be rejected
#[test]
#[should_panic]
fn test_threshold_t5_two_duplicates_among_many_rejected() {
    let (env, admin, client) = setup_test_contract();
    let dup = Address::generate(&env);
    let s2 = Address::generate(&env);
    let s3 = Address::generate(&env);
    let mut v: Vec<Address> = Vec::new(&env);
    v.push_back(dup.clone());
    v.push_back(s2);
    v.push_back(s3);
    v.push_back(dup); // duplicate dup → must panic DuplicateSigner
    client.set_signers(&admin, &v, &2);
}

// T6 — all signers identical must be rejected
#[test]
#[should_panic]
fn test_threshold_t6_all_signers_identical_rejected() {
    let (env, admin, client) = setup_test_contract();
    let same = Address::generate(&env);
    let mut v: Vec<Address> = Vec::new(&env);
    v.push_back(same.clone());
    v.push_back(same.clone());
    v.push_back(same.clone());
    client.set_signers(&admin, &v, &2);
}

// T7 — exact-threshold execution: confirm the tx is NOT executed before the
//       final approval (boundary between N-1 and N approvals)
#[test]
fn test_threshold_t7_exact_threshold_not_fired_before_last_approval() {
    let (env, admin, client) = setup_test_contract();
    let signers = signers_n(&env, &client, &admin, 4, 3); // 3-of-4

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &500);

    let tx_id = client
        .submit_transaction(&from, &to, &500, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // 0 approvals
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed);
    // 1 approval
    client.approve(&tx_id, &signers[0]);
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed, "must not fire after 1/3");
    // 2 approvals (N-1, one before threshold)
    client.approve(&tx_id, &signers[1]);
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed, "must not fire after 2/3");
    // 3rd approval = threshold
    client.approve(&tx_id, &signers[2]);
    assert!(client.get_pending_tx(&tx_id).unwrap().executed, "must fire after 3/3");
}

// T8 — attempting to approve an already-executed tx must panic (AlreadyExecuted)
#[test]
#[should_panic]
fn test_threshold_t8_approve_already_executed_tx_panics() {
    let (env, admin, client) = setup_test_contract();
    let signers = signers_n(&env, &client, &admin, 3, 2); // 2-of-3

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let tx_id = client
        .submit_transaction(&from, &to, &1_000, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // approve up to threshold (executes)
    client.approve(&tx_id, &signers[0]);
    client.approve(&tx_id, &signers[1]);

    // extra approval after execution must panic
    client.approve(&tx_id, &signers[2]);
}

// T9 — threshold 1-of-5: first signer to approve triggers execution immediately
#[test]
fn test_threshold_t9_threshold_one_of_five_executes_on_first_approval() {
    let (env, admin, client) = setup_test_contract();
    let signers = signers_n(&env, &client, &admin, 5, 1); // 1-of-5

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &2_000);

    let tx_id = client
        .submit_transaction(&from, &to, &2_000, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // Any single signer (pick the last one to make it non-trivial) executes immediately
    client.approve(&tx_id, &signers[4]);

    let pending = client.get_pending_tx(&tx_id).expect("missing tx");
    assert!(pending.executed, "1-of-5: single approval must execute");
    assert_eq!(client.get_balance(&to), 2_000);
}

// T10 — changing signers after a pending tx is submitted does not retroactively
//        satisfy or invalidate approval counts for that tx
#[test]
fn test_threshold_t10_signer_change_does_not_retroactively_affect_pending_tx() {
    let (env, admin, client) = setup_test_contract();

    // Initial config: 2-of-3
    let s1 = Address::generate(&env);
    let s2 = Address::generate(&env);
    let s3 = Address::generate(&env);
    let mut v: Vec<Address> = Vec::new(&env);
    v.push_back(s1.clone());
    v.push_back(s2.clone());
    v.push_back(s3.clone());
    client.set_signers(&admin, &v, &2);
    client.set_high_value_threshold(&admin, &1);

    let from = Address::generate(&env);
    let to = Address::generate(&env);
    client.set_balance(&admin, &from, &1_000);

    let tx_id = client
        .submit_transaction(&from, &to, &1_000, &symbol_short!("pay"), &None)
        .expect("expected pending tx");

    // One approval recorded before the signer change
    client.approve(&tx_id, &s1);
    assert_eq!(client.get_approval_count(&tx_id), 1);
    assert!(!client.get_pending_tx(&tx_id).unwrap().executed);

    // Admin reconfigures to 3-of-3 — this changes what future txs require,
    // but the existing pending tx still carries its own stored approval count.
    let s4 = Address::generate(&env);
    let mut v2: Vec<Address> = Vec::new(&env);
    v2.push_back(s2.clone());
    v2.push_back(s3.clone());
    v2.push_back(s4.clone());
    client.set_signers(&admin, &v2, &3);

    // The pending tx's approval count did not change.
    assert_eq!(
        client.get_approval_count(&tx_id),
        1,
        "approval count must be unchanged after signer reconfiguration"
    );
    // The tx was not retroactively executed.
    assert!(
        !client.get_pending_tx(&tx_id).unwrap().executed,
        "pending tx must not be auto-executed by a signer config change"
    );
}
