//! Shared test helpers: challenge/event builders and a store that can be told
//! to fail specific operations (an outage).
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};

use c402::types::{Challenge, ChallengePatch, ChallengeStore, SettlementEvent, StoreError};
use c402::MemoryStore;
use serde_json::Value;

/// ISO timestamp `offset_seconds` from now, in the protocol's format.
pub fn iso_from_now(offset_seconds: i64) -> String {
    let ms = chrono::Utc::now().timestamp_millis() + offset_seconds * 1000;
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms)
        .expect("valid timestamp")
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A challenge that is valid for 10 more minutes.
pub fn challenge(nonce: &str) -> Challenge {
    Challenge {
        nonce: nonce.to_string(),
        api_key_id: "key-1".to_string(),
        amount_cents: 2500,
        currency: "COP".to_string(),
        calls: 50,
        created_at: iso_from_now(-60),
        expires_at: iso_from_now(600),
        paid: false,
        settled_transaction_id: None,
    }
}

/// An APPROVED event for a c402 reference built from `nonce`.
pub fn event(nonce: &str) -> SettlementEvent {
    SettlementEvent {
        reference: format!("c402_{nonce}"),
        status: "APPROVED".to_string(),
        amount_in_cents: 2500,
        currency: "COP".to_string(),
        transaction_id: "tx-1".to_string(),
    }
}

/// A [`ChallengeStore`] delegating to [`MemoryStore`] that can fail named ops.
#[derive(Default)]
pub struct FlakyStore {
    pub inner: MemoryStore,
    pub fail_get: bool,
    pub fail_claim: bool,
    pub fail_incr: bool,
    pub claim_calls: AtomicUsize,
    pub release_calls: AtomicUsize,
}

impl FlakyStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn claim_calls(&self) -> usize {
        self.claim_calls.load(Ordering::SeqCst)
    }

    pub fn release_calls(&self) -> usize {
        self.release_calls.load(Ordering::SeqCst)
    }
}

impl ChallengeStore for FlakyStore {
    fn put(&self, challenge: &Challenge, ttl_seconds: i64) -> Result<(), StoreError> {
        self.inner.put(challenge, ttl_seconds)
    }

    fn get(&self, nonce: &str) -> Result<Option<Challenge>, StoreError> {
        if self.fail_get {
            return Err(StoreError::new("get: ECONNREFUSED"));
        }
        self.inner.get(nonce)
    }

    fn patch(
        &self,
        nonce: &str,
        fields: &ChallengePatch,
        ttl_seconds: i64,
    ) -> Result<(), StoreError> {
        self.inner.patch(nonce, fields, ttl_seconds)
    }

    fn claim_once(&self, nonce: &str, ttl_seconds: i64) -> Result<bool, StoreError> {
        self.claim_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_claim {
            return Err(StoreError::new("claim: ECONNREFUSED"));
        }
        self.inner.claim_once(nonce, ttl_seconds)
    }

    fn release_claim(&self, nonce: &str) -> Result<(), StoreError> {
        self.release_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.release_claim(nonce)
    }

    fn incr(&self, key: &str, by: i64, ttl_seconds: i64) -> Result<i64, StoreError> {
        if self.fail_incr {
            return Err(StoreError::new("incr: ECONNREFUSED"));
        }
        self.inner.incr(key, by, ttl_seconds)
    }

    fn get_number(&self, key: &str) -> Result<Option<i64>, StoreError> {
        self.inner.get_number(key)
    }

    fn set_json(&self, key: &str, value: &Value, ttl_seconds: i64) -> Result<(), StoreError> {
        self.inner.set_json(key, value, ttl_seconds)
    }

    fn get_json(&self, key: &str) -> Result<Option<Value>, StoreError> {
        self.inner.get_json(key)
    }
}
