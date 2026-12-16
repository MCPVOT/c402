//! Core protocol types. Framework agnostic, synchronous.
//!
//! MONEY UNIT RULE (normative): every amount is an integer number of MINOR UNITS
//! (centavos) for COP. `amount_cents` is never a peso value: COP 2,500 is `250_000`.
//! Use [`crate::money`] helpers to convert.

use serde::{Deserialize, Serialize};

/// How long a challenge stays valid before payment must arrive. Default 1800 (30 min).
pub const DEFAULT_CHALLENGE_TTL_SECONDS: i64 = 1800;
/// How long settled challenges stay readable for audit / idempotency. Default 30 days.
pub const DEFAULT_AUDIT_TTL_SECONDS: i64 = 86_400 * 30;
/// Late-arriving webhooks may settle this long after expiry. Default 24 h.
pub const DEFAULT_SETTLEMENT_GRACE_SECONDS: i64 = 86_400;
/// How long a client may still redeem a settled challenge after expiry. Default 24 h.
pub const DEFAULT_REDEMPTION_GRACE_SECONDS: i64 = 86_400;
/// Max simultaneous unpaid challenges per API key (anti-flood). Default 20.
pub const DEFAULT_MAX_OUTSTANDING_PER_KEY: usize = 20;
/// Settlement currency. c402 v2 supports COP only.
pub const DEFAULT_CURRENCY: &str = "COP";

/// Protocol configuration. `redemption_grace_seconds` MUST be >= `settlement_grace_seconds`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct C402Config {
    pub challenge_ttl_seconds: i64,
    pub audit_ttl_seconds: i64,
    pub currency: String,
    pub settlement_grace_seconds: i64,
    pub redemption_grace_seconds: i64,
    pub max_outstanding_per_key: usize,
    pub fail_closed: bool,
}

impl Default for C402Config {
    fn default() -> Self {
        Self {
            challenge_ttl_seconds: DEFAULT_CHALLENGE_TTL_SECONDS,
            audit_ttl_seconds: DEFAULT_AUDIT_TTL_SECONDS,
            currency: "COP".to_string(),
            settlement_grace_seconds: DEFAULT_SETTLEMENT_GRACE_SECONDS,
            redemption_grace_seconds: DEFAULT_REDEMPTION_GRACE_SECONDS,
            max_outstanding_per_key: DEFAULT_MAX_OUTSTANDING_PER_KEY,
            fail_closed: true,
        }
    }
}

/// A single-use payment challenge bound to an API key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Challenge {
    pub nonce: String,
    pub api_key_id: String,
    /// Integer minor units (centavos). Never pesos.
    pub amount_cents: i64,
    pub currency: String,
    /// How many API calls this payment unlocks.
    pub calls: i64,
    pub created_at: String,
    pub expires_at: String,
    pub paid: bool,
    /// Provider transaction id once settled (audit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled_transaction_id: Option<String>,
}

impl Challenge {
    /// True when the record is shaped such that settlement can trust it.
    pub fn is_well_formed(&self) -> bool {
        !self.nonce.is_empty()
            && !self.api_key_id.is_empty()
            && self.amount_cents > 0
            && !self.currency.is_empty()
            && self.calls > 0
    }
}

/// Raw provider payment event, normalised across providers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettlementEvent {
    pub reference: String,
    pub status: String,
    pub amount_in_cents: i64,
    pub currency: String,
    pub transaction_id: String,
}

/// Fields that are not authoritative and may be patched after settlement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChallengePatch {
    pub paid: Option<bool>,
    pub settled_transaction_id: Option<String>,
}

/// The store could not answer. This is an OUTAGE, not a miss.
///
/// Every method on [`ChallengeStore`] returns this on transport failure. The
/// caller must turn it into `store_unavailable` (HTTP 503 + Retry-After) so the
/// payment provider retries instead of a real payment being dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

impl StoreError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "c402 store error: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

/// The credit ledger could not write or read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerError(pub String);

impl LedgerError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "c402 ledger error: {}", self.0)
    }
}

impl std::error::Error for LedgerError {}

impl From<StoreError> for LedgerError {
    fn from(value: StoreError) -> Self {
        LedgerError(value.0)
    }
}

/// Storage contract. See CONFORMANCE.md section 6.
///
/// Returning `Err` means the store could not answer. That is protocol
/// information: the webhook adapter answers 503 and the provider retries.
/// `Ok(false)` from [`ChallengeStore::claim_once`] means the claim was taken by
/// another delivery (a lost race) - answered 200 idempotently.
pub trait ChallengeStore {
    /// Persist a new challenge. MUST NOT overwrite an existing nonce.
    fn put(&self, challenge: &Challenge, ttl_seconds: i64) -> Result<(), StoreError>;
    /// Read a challenge. `Ok(None)` is a trustworthy miss: the store answered.
    fn get(&self, nonce: &str) -> Result<Option<Challenge>, StoreError>;
    /// Best-effort read-modify-write of non-authoritative fields.
    fn patch(
        &self,
        nonce: &str,
        fields: &ChallengePatch,
        ttl_seconds: i64,
    ) -> Result<(), StoreError>;
    /// Atomically claim a nonce (`SET ... NX`). MUST return `true` exactly once
    /// across N concurrent callers.
    fn claim_once(&self, nonce: &str, ttl_seconds: i64) -> Result<bool, StoreError>;
    /// Release a claim that was taken but could not be turned into a grant.
    /// Must be idempotent.
    fn release_claim(&self, nonce: &str) -> Result<(), StoreError>;
    /// Increment a counter with TTL, returning the new value.
    fn incr(&self, key: &str, by: i64, ttl_seconds: i64) -> Result<i64, StoreError>;
    /// Read a counter. `Ok(None)` when absent.
    fn get_number(&self, key: &str) -> Result<Option<i64>, StoreError>;
    /// Generic JSON value with TTL (outstanding index, subscriptions, ...).
    fn set_json(
        &self,
        key: &str,
        value: &serde_json::Value,
        ttl_seconds: i64,
    ) -> Result<(), StoreError>;
    /// Generic JSON value. `Ok(None)` when absent.
    fn get_json(&self, key: &str) -> Result<Option<serde_json::Value>, StoreError>;
}

/// Prepaid credits. `deduct` returns the remaining balance, or `-1` when the
/// caller had nothing left.
pub trait CreditLedger {
    fn add(&self, api_key_id: &str, credits: i64) -> Result<i64, LedgerError>;
    fn balance(&self, api_key_id: &str) -> Result<i64, LedgerError>;
    fn deduct(&self, api_key_id: &str) -> Result<i64, LedgerError>;
}

/// Stable machine-readable settlement outcome. A harness branches on this,
/// never on prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettleReason {
    /// Store unreachable. Retryable (HTTP 503 + Retry-After).
    StoreUnavailable,
    /// The reference is not a c402 challenge on this server (HTTP 200).
    UnknownChallenge,
    /// Duplicate delivery, already granted (HTTP 200).
    AlreadySettled,
    /// Under or over payment, terminal (HTTP 409).
    AmountMismatch,
    /// Wrong currency, terminal (HTTP 409).
    CurrencyMismatch,
    /// Provider status does not mean money moved (HTTP 200).
    InvalidStatus,
    /// Stored record is corrupt; retrying cannot repair it (HTTP 200).
    InvalidChallenge,
    /// Settlement arrived after the grace window (HTTP 410).
    ExpiredBeyondGrace,
    /// Another concurrent delivery won the claim (HTTP 200).
    ClaimLost,
    /// Claim released; a retry can still grant (HTTP 503, retryable).
    GrantFailed,
}

impl SettleReason {
    /// The wire name used by the TypeScript implementation and the README table.
    pub fn as_str(self) -> &'static str {
        match self {
            SettleReason::StoreUnavailable => "store_unavailable",
            SettleReason::UnknownChallenge => "unknown_challenge",
            SettleReason::AlreadySettled => "already_settled",
            SettleReason::AmountMismatch => "amount_mismatch",
            SettleReason::CurrencyMismatch => "currency_mismatch",
            SettleReason::InvalidStatus => "invalid_status",
            SettleReason::InvalidChallenge => "invalid_challenge",
            SettleReason::ExpiredBeyondGrace => "expired_beyond_grace",
            SettleReason::ClaimLost => "claim_lost",
            SettleReason::GrantFailed => "grant_failed",
        }
    }

    /// True when the provider should retry the delivery (HTTP 503).
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            SettleReason::StoreUnavailable | SettleReason::GrantFailed
        )
    }

    /// The HTTP status an adapter should answer with (matches the README table).
    pub fn http_status(self) -> u16 {
        match self {
            SettleReason::AmountMismatch | SettleReason::CurrencyMismatch => 409,
            SettleReason::ExpiredBeyondGrace => 410,
            SettleReason::StoreUnavailable | SettleReason::GrantFailed => 503,
            _ => 200,
        }
    }
}

impl std::fmt::Display for SettleReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Outcome of [`crate::challenge::settle_and_grant`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleResult {
    /// Credits granted exactly once.
    Settled { granted: i64, challenge: Challenge },
    /// No credits granted; `reason` says why.
    Refused {
        reason: SettleReason,
        challenge: Option<Challenge>,
    },
}

impl SettleResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, SettleResult::Settled { .. })
    }

    pub fn reason(&self) -> Option<SettleReason> {
        match self {
            SettleResult::Settled { .. } => None,
            SettleResult::Refused { reason, .. } => Some(*reason),
        }
    }

    pub fn granted(&self) -> Option<i64> {
        match self {
            SettleResult::Settled { granted, .. } => Some(*granted),
            SettleResult::Refused { .. } => None,
        }
    }
}
