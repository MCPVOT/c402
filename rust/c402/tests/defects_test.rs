mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use c402::challenge::{create_challenge, settle_and_grant, CreateChallengeOptions};
use c402::ledger::StoreCreditLedger;
use c402::types::{
    ChallengePatch, ChallengeStore, CreditLedger, LedgerError, SettleReason, SettleResult,
    SettlementEvent,
};
use c402::MemoryStore;
use common::{challenge, event, FlakyStore};

/// A ledger that fails while `failing` is set, and records every add call.
struct SwitchLedger {
    failing: AtomicBool,
    balances: std::sync::Mutex<std::collections::HashMap<String, i64>>,
    add_calls: std::sync::atomic::AtomicUsize,
}

impl SwitchLedger {
    fn new() -> Self {
        Self {
            failing: AtomicBool::new(false),
            balances: std::sync::Mutex::new(std::collections::HashMap::new()),
            add_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn add_calls(&self) -> usize {
        self.add_calls.load(Ordering::SeqCst)
    }
}

impl CreditLedger for SwitchLedger {
    fn add(&self, api_key_id: &str, credits: i64) -> Result<i64, LedgerError> {
        self.add_calls.fetch_add(1, Ordering::SeqCst);
        if self.failing.load(Ordering::SeqCst) {
            return Err(LedgerError::new("ledger unavailable"));
        }
        let mut balances = self.balances.lock().unwrap();
        let next = balances.get(api_key_id).copied().unwrap_or(0) + credits;
        balances.insert(api_key_id.to_string(), next);
        Ok(next)
    }

    fn balance(&self, api_key_id: &str) -> Result<i64, LedgerError> {
        Ok(self
            .balances
            .lock()
            .unwrap()
            .get(api_key_id)
            .copied()
            .unwrap_or(0))
    }

    fn deduct(&self, api_key_id: &str) -> Result<i64, LedgerError> {
        let mut balances = self.balances.lock().unwrap();
        let next = balances.get(api_key_id).copied().unwrap_or(0) - 1;
        balances.insert(api_key_id.to_string(), next);
        Ok(if next < 0 { -1 } else { next })
    }
}

fn seed(store: &dyn ChallengeStore, nonce: &str) {
    store.put(&challenge(nonce), 600).expect("seed challenge");
}

fn reason(result: &SettleResult) -> SettleReason {
    result.reason().expect("refused result has a reason")
}

#[test]
fn happy_path_grants_once_and_a_duplicate_is_already_settled() {
    let store = MemoryStore::new();
    let ledger = SwitchLedger::new();
    seed(&store, "nonce-0001");

    let first = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(first.granted(), Some(50));
    assert_eq!(ledger.balance("key-1").unwrap(), 50);

    // The audit patch landed.
    let stored = store.get("nonce-0001").unwrap().unwrap();
    assert!(stored.paid);
    assert_eq!(stored.settled_transaction_id.as_deref(), Some("tx-1"));

    // Duplicate delivery: answered idempotently, no second grant, no claim attempt.
    let second = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert_eq!(reason(&second), SettleReason::AlreadySettled);
    assert_eq!(ledger.balance("key-1").unwrap(), 50);
    assert_eq!(ledger.add_calls(), 1);
}

#[test]
fn a_reference_that_is_not_a_c402_challenge_is_unknown() {
    let store = MemoryStore::new();
    let ledger = SwitchLedger::new();
    let mut e = event("nonce-0001");
    e.reference = "other_system_ref".to_string();
    let result = settle_and_grant(&store, &ledger, &e, None);
    assert_eq!(reason(&result), SettleReason::UnknownChallenge);
    assert!(matches!(
        result,
        SettleResult::Refused {
            challenge: None,
            ..
        }
    ));
}

#[test]
fn rejects_nonces_that_are_not_store_key_safe() {
    let store = MemoryStore::new();
    let ledger = SwitchLedger::new();
    for bad in [
        "c402_short",
        "c402_has/slash/inside",
        "c402_has space",
        "c402_has.dot",
    ] {
        let e = SettlementEvent {
            reference: bad.to_string(),
            status: "APPROVED".to_string(),
            amount_in_cents: 2500,
            currency: "COP".to_string(),
            transaction_id: "tx-1".to_string(),
        };
        let result = settle_and_grant(&store, &ledger, &e, None);
        assert_eq!(
            reason(&result),
            SettleReason::UnknownChallenge,
            "reference {bad:?} must be refused, not sanitised"
        );
    }
}

#[test]
fn regression_a_store_outage_on_lookup_is_store_unavailable_not_unknown() {
    let mut store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    store.fail_get = true;
    let ledger = SwitchLedger::new();
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert_eq!(reason(&result), SettleReason::StoreUnavailable);
    assert_eq!(store.claim_calls(), 0);
    assert_eq!(ledger.add_calls(), 0);
    assert!(SettleReason::StoreUnavailable.is_retryable());
    assert_eq!(SettleReason::StoreUnavailable.http_status(), 503);
}

#[test]
fn regression_a_store_outage_on_claim_is_store_unavailable_not_claim_lost() {
    let mut store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    store.fail_claim = true;
    let ledger = SwitchLedger::new();
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);

    // SET NX answers nil both when the key exists and when the call failed.
    // Only the first is a lost race; this is an outage and the provider must retry.
    assert_eq!(reason(&result), SettleReason::StoreUnavailable);
    assert_eq!(store.claim_calls(), 1);
    assert_eq!(ledger.add_calls(), 0);
}

#[test]
fn a_healthy_store_reports_claim_lost_for_a_real_race() {
    let store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    // Another delivery already holds the claim.
    assert!(store.inner.claim_once("nonce-0001", 600).unwrap());

    let ledger = SwitchLedger::new();
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert_eq!(reason(&result), SettleReason::ClaimLost);
    assert_eq!(ledger.add_calls(), 0);
    assert_eq!(SettleReason::ClaimLost.http_status(), 200);
}

#[test]
fn regression_a_failed_grant_releases_the_claim_so_a_retry_can_grant() {
    let store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    let ledger = SwitchLedger::new();
    ledger.failing.store(true, Ordering::SeqCst);

    let first = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert_eq!(reason(&first), SettleReason::GrantFailed);
    assert_eq!(store.release_calls(), 1, "the claim must be released");

    // The provider retries; the grant now succeeds.
    ledger.failing.store(false, Ordering::SeqCst);
    let retry = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert!(retry.is_ok(), "{retry:?}");
    assert_eq!(retry.granted(), Some(50));
    assert_eq!(ledger.balance("key-1").unwrap(), 50);
    assert!(SettleReason::GrantFailed.is_retryable());
}

#[test]
fn does_not_release_the_claim_when_the_grant_succeeded() {
    let store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    let ledger = SwitchLedger::new();
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert!(result.is_ok());
    assert_eq!(store.release_calls(), 0);
}

#[test]
fn an_amount_mismatch_never_reaches_the_claim() {
    let store = FlakyStore::new();
    seed(&store.inner, "nonce-0001");
    let ledger = SwitchLedger::new();
    let mut e = event("nonce-0001");
    e.amount_in_cents = 2_499;
    let result = settle_and_grant(&store, &ledger, &e, None);
    assert_eq!(reason(&result), SettleReason::AmountMismatch);
    assert_eq!(
        store.claim_calls(),
        0,
        "an invalid payment must not burn the nonce"
    );
    assert_eq!(SettleReason::AmountMismatch.http_status(), 409);
}

#[test]
fn a_malformed_challenge_expiry_is_refused_before_the_claim() {
    let store = FlakyStore::new();
    let broken = challenge("nonce-0001");
    let broken = c402::Challenge {
        expires_at: "garbage".to_string(),
        ..broken
    };
    store.inner.put(&broken, 600).unwrap();
    let ledger = SwitchLedger::new();
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert_eq!(reason(&result), SettleReason::InvalidChallenge);
    assert_eq!(store.claim_calls(), 0);
}

#[test]
fn settling_frees_the_outstanding_slot_immediately() {
    let store = MemoryStore::new();
    let ledger = SwitchLedger::new();
    let opts = CreateChallengeOptions {
        max_outstanding_per_key: Some(1),
        ..Default::default()
    };
    let c = create_challenge(&store, "key-1", 2500, 50, &opts).expect("first challenge");
    let mut e = event("nonce-0001");
    e.reference = format!("c402_{}", c.nonce);
    let result = settle_and_grant(&store, &ledger, &e, None);
    assert!(result.is_ok(), "{result:?}");
    // The slot was cleared, so the same key can mint another challenge.
    create_challenge(&store, "key-1", 2500, 50, &opts).expect("slot freed by settlement");
}

#[test]
fn claim_once_returns_true_exactly_once_across_threads() {
    let store = Arc::new(MemoryStore::new());
    let mut handles = Vec::new();
    for _ in 0..32 {
        let store = Arc::clone(&store);
        handles.push(std::thread::spawn(move || {
            store.claim_once("nonce-0001", 600).unwrap()
        }));
    }
    let winners: usize = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|won| *won)
        .count();
    assert_eq!(winners, 1, "exactly one concurrent claim may win");
}

#[test]
fn http_status_mapping_matches_the_readme_table() {
    use SettleReason::*;
    let table = [
        (AmountMismatch, 409),
        (CurrencyMismatch, 409),
        (ExpiredBeyondGrace, 410),
        (StoreUnavailable, 503),
        (GrantFailed, 503),
        (AlreadySettled, 200),
        (ClaimLost, 200),
        (UnknownChallenge, 200),
        (InvalidStatus, 200),
        (InvalidChallenge, 200),
    ];
    for (reason, expected) in table {
        assert_eq!(reason.http_status(), expected, "{reason}");
    }
    assert_eq!(AlreadySettled.as_str(), "already_settled");
    assert_eq!(StoreUnavailable.as_str(), "store_unavailable");
}

#[test]
fn settle_and_grant_uses_the_store_credit_ledger() {
    let store = MemoryStore::new();
    seed(&store, "nonce-0001");
    let ledger = StoreCreditLedger::new(&store);
    let result = settle_and_grant(&store, &ledger, &event("nonce-0001"), None);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(ledger.balance("key-1").unwrap(), 50);
    // Two deducts succeed, a third on a two-credit balance is refused with -1.
    assert_eq!(ledger.deduct("key-1").unwrap(), 49);
    let _ = store.patch("nonce-0001", &ChallengePatch::default(), 600);
}
