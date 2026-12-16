//! In-process store for tests, local development and single-instance deployments.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::types::{Challenge, ChallengePatch, ChallengeStore, StoreError};
use serde_json::Value;

#[derive(Debug, Clone)]
struct Entry {
    number: Option<i64>,
    json: Option<Value>,
    challenge: Option<Challenge>,
    expires_at: Instant,
}

impl Entry {
    fn is_expired(&self, now: Instant) -> bool {
        self.expires_at <= now
    }
}

/// In-process [`ChallengeStore`].
///
/// Atomicity: every mutating method takes the mutex for the whole read-check-write,
/// so `claim_once` is a true set-if-absent even under many threads.
#[derive(Debug, Default)]
pub struct MemoryStore {
    map: Mutex<HashMap<String, Entry>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_map<T>(&self, f: impl FnOnce(&mut HashMap<String, Entry>) -> T) -> T {
        let mut guard = self
            .map
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&mut guard)
    }

    fn live_entry<'a>(
        map: &'a mut HashMap<String, Entry>,
        key: &str,
        now: Instant,
    ) -> Option<&'a mut Entry> {
        let expired = map.get(key).map(|e| e.is_expired(now)).unwrap_or(false);
        if expired {
            map.remove(key);
        }
        map.get_mut(key)
    }

    /// Number of live keys (test helper).
    pub fn len(&self) -> usize {
        let now = Instant::now();
        self.with_map(|map| map.values().filter(|e| !e.is_expired(now)).count())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn challenge_key(nonce: &str) -> String {
    format!("c402:challenge:{nonce}")
}

fn paid_key(nonce: &str) -> String {
    format!("c402:paid:{nonce}")
}

impl ChallengeStore for MemoryStore {
    fn put(&self, challenge: &Challenge, ttl_seconds: i64) -> Result<(), StoreError> {
        let now = Instant::now();
        self.with_map(|map| {
            if Self::live_entry(map, &challenge_key(&challenge.nonce), now).is_some() {
                return Err(StoreError::new("c402: nonce already exists"));
            }
            map.insert(
                challenge_key(&challenge.nonce),
                Entry {
                    number: None,
                    json: None,
                    challenge: Some(challenge.clone()),
                    expires_at: now + Duration::from_secs(ttl_seconds.max(0) as u64),
                },
            );
            Ok(())
        })
    }

    fn get(&self, nonce: &str) -> Result<Option<Challenge>, StoreError> {
        let now = Instant::now();
        self.with_map(|map| {
            Ok(Self::live_entry(map, &challenge_key(nonce), now).and_then(|e| e.challenge.clone()))
        })
    }

    fn patch(
        &self,
        nonce: &str,
        fields: &ChallengePatch,
        ttl_seconds: i64,
    ) -> Result<(), StoreError> {
        let now = Instant::now();
        self.with_map(|map| {
            let Some(entry) = Self::live_entry(map, &challenge_key(nonce), now) else {
                return Ok(());
            };
            if let Some(challenge) = entry.challenge.as_mut() {
                if let Some(paid) = fields.paid {
                    challenge.paid = paid;
                }
                if let Some(tx) = &fields.settled_transaction_id {
                    challenge.settled_transaction_id = Some(tx.clone());
                }
            }
            entry.expires_at = now + Duration::from_secs(ttl_seconds.max(0) as u64);
            Ok(())
        })
    }

    fn claim_once(&self, nonce: &str, ttl_seconds: i64) -> Result<bool, StoreError> {
        let now = Instant::now();
        let key = paid_key(nonce);
        self.with_map(|map| {
            if Self::live_entry(map, &key, now).is_some() {
                return Ok(false);
            }
            map.insert(
                key.clone(),
                Entry {
                    number: Some(1),
                    json: None,
                    challenge: None,
                    expires_at: now + Duration::from_secs(ttl_seconds.max(0) as u64),
                },
            );
            Ok(true)
        })
    }

    fn release_claim(&self, nonce: &str) -> Result<(), StoreError> {
        let key = paid_key(nonce);
        self.with_map(|map| {
            map.remove(&key);
        });
        Ok(())
    }

    fn incr(&self, key: &str, by: i64, ttl_seconds: i64) -> Result<i64, StoreError> {
        let now = Instant::now();
        self.with_map(|map| {
            let current = Self::live_entry(map, key, now)
                .and_then(|e| e.number)
                .unwrap_or(0);
            let next = current + by;
            map.insert(
                key.to_string(),
                Entry {
                    number: Some(next),
                    json: None,
                    challenge: None,
                    expires_at: now + Duration::from_secs(ttl_seconds.max(0) as u64),
                },
            );
            Ok(next)
        })
    }

    fn get_number(&self, key: &str) -> Result<Option<i64>, StoreError> {
        let now = Instant::now();
        self.with_map(|map| Ok(Self::live_entry(map, key, now).and_then(|e| e.number)))
    }

    fn set_json(&self, key: &str, value: &Value, ttl_seconds: i64) -> Result<(), StoreError> {
        let now = Instant::now();
        self.with_map(|map| {
            map.insert(
                key.to_string(),
                Entry {
                    number: None,
                    json: Some(value.clone()),
                    challenge: None,
                    expires_at: now + Duration::from_secs(ttl_seconds.max(0) as u64),
                },
            );
            Ok(())
        })
    }

    fn get_json(&self, key: &str) -> Result<Option<Value>, StoreError> {
        let now = Instant::now();
        self.with_map(|map| Ok(Self::live_entry(map, key, now).and_then(|e| e.json.clone())))
    }
}
