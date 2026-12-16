//! Server-side settlement verification. Runs BEFORE any credit is granted.

use crate::clock::parse_rfc3339_ms;
use crate::types::{Challenge, SettleReason, SettlementEvent};

/// Provider statuses that mean money actually moved.
pub const DEFAULT_SETTLEABLE_STATUSES: &[&str] = &["APPROVED", "COMPLETED"];

/// Options for [`verify_settlement`].
#[derive(Debug, Clone)]
pub struct VerifyOptions {
    /// Late-arriving webhooks may settle this long after expiry. Default 86 400 (24 h).
    pub grace_seconds: i64,
    /// Provider statuses that mean money moved. Default `APPROVED`, `COMPLETED`.
    pub allowed_statuses: Vec<String>,
    /// Injectable clock (Unix milliseconds). Defaults to now.
    pub now_ms: Option<i64>,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self {
            grace_seconds: 86_400,
            allowed_statuses: DEFAULT_SETTLEABLE_STATUSES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            now_ms: None,
        }
    }
}

/// Result of settlement verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyResult {
    Ok,
    Refused(SettleReason),
}

impl VerifyResult {
    pub fn is_ok(&self) -> bool {
        matches!(self, VerifyResult::Ok)
    }

    pub fn reason(&self) -> Option<SettleReason> {
        match self {
            VerifyResult::Ok => None,
            VerifyResult::Refused(reason) => Some(*reason),
        }
    }
}

/// Verify a provider event against the stored challenge.
///
/// Checks, in order:
///  1. status means money moved
///  2. amount matches the stored challenge exactly (integer minor units)
///  3. currency matches the stored challenge
///  4. the challenge has not passed its settlement grace window
///
/// Never trust the checkout URL, the reference or client claims.
pub fn verify_settlement(
    challenge: &Challenge,
    event: &SettlementEvent,
    opts: &VerifyOptions,
) -> VerifyResult {
    let now = opts.now_ms.unwrap_or_else(crate::clock::now_ms);

    if !opts.allowed_statuses.iter().any(|s| s == &event.status) {
        return VerifyResult::Refused(SettleReason::InvalidStatus);
    }

    if event.amount_in_cents != challenge.amount_cents {
        return VerifyResult::Refused(SettleReason::AmountMismatch);
    }

    if event.currency.to_uppercase() != challenge.currency.to_uppercase() {
        return VerifyResult::Refused(SettleReason::CurrencyMismatch);
    }

    // Fail closed: an unparseable TTL must never be read as "still valid".
    let Some(expires_at) = parse_rfc3339_ms(&challenge.expires_at) else {
        return VerifyResult::Refused(SettleReason::InvalidChallenge);
    };
    if now > expires_at + opts.grace_seconds * 1000 {
        return VerifyResult::Refused(SettleReason::ExpiredBeyondGrace);
    }

    VerifyResult::Ok
}
