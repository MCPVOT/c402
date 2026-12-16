//! Prepaid credit ledger over a [`ChallengeStore`].

use crate::types::{ChallengeStore, CreditLedger, LedgerError};

const CREDITS_PREFIX: &str = "c402:credits:";
/// Default credit TTL: 90 days.
pub const DEFAULT_CREDIT_TTL_SECONDS: i64 = 86_400 * 90;

/// Credit ledger backed by a [`ChallengeStore`] counter.
///
/// `deduct` is a single atomic `incr(-1)` followed by a compensating rollback
/// when the result goes negative. That keeps the common path to one round
/// trip. For multi-region or high-concurrency deployments use a Lua/EVAL store
/// method instead (see CONFORMANCE.md, "Ledger atomicity").
#[derive(Clone)]
pub struct StoreCreditLedger<'a> {
    store: &'a dyn ChallengeStore,
    ttl_seconds: i64,
}

impl<'a> StoreCreditLedger<'a> {
    pub fn new(store: &'a dyn ChallengeStore) -> Self {
        Self {
            store,
            ttl_seconds: DEFAULT_CREDIT_TTL_SECONDS,
        }
    }

    pub fn with_ttl(store: &'a dyn ChallengeStore, ttl_seconds: i64) -> Self {
        Self { store, ttl_seconds }
    }

    fn key(api_key_id: &str) -> String {
        format!("{CREDITS_PREFIX}{api_key_id}")
    }
}

impl CreditLedger for StoreCreditLedger<'_> {
    fn add(&self, api_key_id: &str, credits: i64) -> Result<i64, LedgerError> {
        if credits <= 0 {
            return Err(LedgerError::new("credits must be a positive integer"));
        }
        self.store
            .incr(&Self::key(api_key_id), credits, self.ttl_seconds)
            .map_err(LedgerError::from)
    }

    fn balance(&self, api_key_id: &str) -> Result<i64, LedgerError> {
        Ok(self
            .store
            .get_number(&Self::key(api_key_id))
            .map_err(LedgerError::from)?
            .unwrap_or(0))
    }

    fn deduct(&self, api_key_id: &str) -> Result<i64, LedgerError> {
        let key = Self::key(api_key_id);
        let remaining = self
            .store
            .incr(&key, -1, self.ttl_seconds)
            .map_err(LedgerError::from)?;
        if remaining < 0 {
            // Compensating rollback: one credit of overshoot, not the whole balance.
            let _ = self.store.incr(&key, 1, self.ttl_seconds);
            return Ok(-1);
        }
        Ok(remaining)
    }
}
