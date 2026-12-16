//! Challenge lifecycle, settlement orchestration and retry authorisation.

use std::collections::HashMap;

use crate::clock::{format_rfc3339_ms, now_ms, parse_rfc3339_ms};
use crate::money::is_valid_amount_cents;
use crate::settlement::{verify_settlement, VerifyOptions};
use crate::types::{
    C402Config, Challenge, ChallengePatch, ChallengeStore, CreditLedger, SettleReason,
    SettleResult, SettlementEvent, StoreError, DEFAULT_CHALLENGE_TTL_SECONDS, DEFAULT_CURRENCY,
    DEFAULT_MAX_OUTSTANDING_PER_KEY, DEFAULT_REDEMPTION_GRACE_SECONDS,
};
use crate::wompi::parse_nonce_from_reference;
use uuid::Uuid;

const OUTSTANDING_PREFIX: &str = "c402:outstanding:";

/// Too many unpaid challenges for one API key (anti-flood cap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChallengeLimitError {
    pub outstanding: usize,
    pub limit: usize,
}

impl std::fmt::Display for ChallengeLimitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "c402: too many unpaid challenges ({}/{})",
            self.outstanding, self.limit
        )
    }
}

impl std::error::Error for ChallengeLimitError {}

/// Options for [`create_challenge`]. `None` fields fall back to the protocol defaults.
#[derive(Debug, Clone, Default)]
pub struct CreateChallengeOptions {
    pub ttl_seconds: Option<i64>,
    pub currency: Option<String>,
    pub max_outstanding_per_key: Option<usize>,
    pub now_ms: Option<i64>,
}

/// Errors from [`create_challenge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateChallengeError {
    /// `amount_cents` was not a positive integer in minor units.
    InvalidAmount,
    /// `calls` was not a positive integer.
    InvalidCalls,
    /// The per-key outstanding cap is reached.
    Limit(ChallengeLimitError),
    /// The store could not persist the challenge (outage).
    Store(StoreError),
}

impl std::fmt::Display for CreateChallengeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CreateChallengeError::InvalidAmount => {
                write!(
                    f,
                    "c402: amountCents must be a positive integer in minor units"
                )
            }
            CreateChallengeError::InvalidCalls => {
                write!(f, "c402: calls must be a positive integer")
            }
            CreateChallengeError::Limit(limit) => write!(f, "{limit}"),
            CreateChallengeError::Store(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for CreateChallengeError {}

impl From<StoreError> for CreateChallengeError {
    fn from(value: StoreError) -> Self {
        CreateChallengeError::Store(value)
    }
}

/// nonce -> Unix ms at which the challenge stops counting as outstanding.
type OutstandingIndex = HashMap<String, i64>;

fn read_live_outstanding(store: &dyn ChallengeStore, key: &str, now: i64) -> OutstandingIndex {
    let mut live = OutstandingIndex::new();
    // A read failure degrades to an empty index on purpose: the cap is an
    // anti-flood mitigation and `put` fails closed anyway when the store is down.
    let Ok(Some(value)) = store.get_json(key) else {
        return live;
    };
    if let Some(object) = value.as_object() {
        for (nonce, expires_at) in object {
            if let Some(ms) = expires_at.as_i64() {
                if ms > now {
                    live.insert(nonce.clone(), ms);
                }
            }
        }
    }
    live
}

fn clear_outstanding(store: &dyn ChallengeStore, api_key_id: &str, nonce: &str, ttl_seconds: i64) {
    let key = format!("{OUTSTANDING_PREFIX}{api_key_id}");
    // Best effort: the expiry sweep in read_live_outstanding is the backstop.
    let Ok(Some(value)) = store.get_json(&key) else {
        return;
    };
    let Some(object) = value.as_object() else {
        return;
    };
    if !object.contains_key(nonce) {
        return;
    }
    let mut pruned = object.clone();
    pruned.remove(nonce);
    let _ = store.set_json(&key, &serde_json::Value::Object(pruned), ttl_seconds);
}

/// Create a single-use payment challenge bound to an API key.
///
/// Anti-flood: a per-key index caps how many unpaid challenges may exist at
/// once, so one caller cannot fill the store. Expired challenges are pruned on
/// read, so abandoning a challenge never blocks a later purchase.
pub fn create_challenge(
    store: &dyn ChallengeStore,
    api_key_id: &str,
    amount_cents: i64,
    calls: i64,
    opts: &CreateChallengeOptions,
) -> Result<Challenge, CreateChallengeError> {
    if !is_valid_amount_cents(amount_cents) {
        return Err(CreateChallengeError::InvalidAmount);
    }
    if calls <= 0 {
        return Err(CreateChallengeError::InvalidCalls);
    }

    let ttl = opts.ttl_seconds.unwrap_or(DEFAULT_CHALLENGE_TTL_SECONDS);
    let currency = opts
        .currency
        .clone()
        .unwrap_or_else(|| DEFAULT_CURRENCY.to_string());
    let limit = opts
        .max_outstanding_per_key
        .unwrap_or(DEFAULT_MAX_OUTSTANDING_PER_KEY);
    let now = opts.now_ms.unwrap_or_else(now_ms);

    let outstanding_key = format!("{OUTSTANDING_PREFIX}{api_key_id}");
    let mut index = read_live_outstanding(store, &outstanding_key, now);
    if index.len() >= limit {
        return Err(CreateChallengeError::Limit(ChallengeLimitError {
            outstanding: index.len(),
            limit,
        }));
    }

    let nonce = Uuid::new_v4().to_string();
    let expires_at_ms = now + ttl * 1000;
    let challenge = Challenge {
        nonce: nonce.clone(),
        api_key_id: api_key_id.to_string(),
        amount_cents,
        currency,
        calls,
        created_at: format_rfc3339_ms(now),
        expires_at: format_rfc3339_ms(expires_at_ms),
        paid: false,
        settled_transaction_id: None,
    };

    store.put(&challenge, ttl)?;
    index.insert(nonce, expires_at_ms);
    let index_value = serde_json::Value::Object(
        index
            .into_iter()
            .map(|(nonce, ms)| (nonce, serde_json::Value::from(ms)))
            .collect(),
    );
    store.set_json(&outstanding_key, &index_value, ttl * 2)?;

    Ok(challenge)
}

/// Why a retry was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAuthorization {
    Ok,
    NotOwner,
    Unpaid,
    Expired,
}

impl RetryAuthorization {
    pub fn reason_str(self) -> &'static str {
        match self {
            RetryAuthorization::Ok => "ok",
            RetryAuthorization::NotOwner => "not_owner",
            RetryAuthorization::Unpaid => "unpaid",
            RetryAuthorization::Expired => "expired",
        }
    }
}

/// Authorise a client retry that presents `X-402-Payment-Id`.
///
/// The challenge must belong to the caller, be settled, and be inside the
/// redemption window (TTL plus grace).
pub fn authorize_retry(
    challenge: &Challenge,
    api_key_id: &str,
    now_ms_value: Option<i64>,
    grace_seconds: Option<i64>,
) -> RetryAuthorization {
    if challenge.api_key_id != api_key_id {
        return RetryAuthorization::NotOwner;
    }
    if !challenge.paid {
        return RetryAuthorization::Unpaid;
    }
    // Fail closed on an unparseable timestamp: a corrupted record must never
    // authorise a retry.
    let Some(expires_at) = parse_rfc3339_ms(&challenge.expires_at) else {
        return RetryAuthorization::Expired;
    };
    let now = now_ms_value.unwrap_or_else(now_ms);
    let grace = grace_seconds.unwrap_or(DEFAULT_REDEMPTION_GRACE_SECONDS);
    if now > expires_at + grace * 1000 {
        return RetryAuthorization::Expired;
    }
    RetryAuthorization::Ok
}

/// The authoritative settlement flow.
///
/// Order matters and must not be reordered:
///   1. resolve the challenge from the provider reference
///   2. verify amount + currency + status against the stored challenge
///   3. atomically claim the nonce (`claim_once`) - the ONLY gate against double grants
///   4. grant credits
///   5. record the paid flag + transaction id for audit
///
/// Failure handling is part of the contract:
///   * store unreachable during lookup => `store_unavailable`, NOT `unknown_challenge`
///   * store unreachable during claim => `store_unavailable`, NOT `claim_lost`
///   * credit grant fails after the claim => the claim is released and
///     `grant_failed` is returned, so the provider's retry can still grant
///   * audit patch fails after a successful grant => credits stand, the claim
///     stays taken, duplicate deliveries are answered idempotently
pub fn settle_and_grant(
    store: &dyn ChallengeStore,
    ledger: &dyn CreditLedger,
    event: &SettlementEvent,
    config: Option<&C402Config>,
) -> SettleResult {
    let default_config = C402Config::default();
    let cfg = config.unwrap_or(&default_config);

    let Some(nonce) = parse_nonce_from_reference(&event.reference) else {
        return SettleResult::Refused {
            reason: SettleReason::UnknownChallenge,
            challenge: None,
        };
    };
    let nonce = nonce.to_string();

    let challenge = match store.get(&nonce) {
        Ok(challenge) => challenge,
        Err(_) => {
            return SettleResult::Refused {
                reason: SettleReason::StoreUnavailable,
                challenge: None,
            }
        }
    };

    let Some(challenge) = challenge else {
        // A miss is only trustworthy when the store itself answered: an Err
        // above was already mapped to store_unavailable.
        return SettleResult::Refused {
            reason: SettleReason::UnknownChallenge,
            challenge: None,
        };
    };

    if challenge.paid {
        return SettleResult::Refused {
            reason: SettleReason::AlreadySettled,
            challenge: Some(challenge),
        };
    }

    let verify = verify_settlement(
        &challenge,
        event,
        &VerifyOptions {
            grace_seconds: cfg.settlement_grace_seconds,
            allowed_statuses: crate::settlement::DEFAULT_SETTLEABLE_STATUSES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            now_ms: None,
        },
    );
    if !verify.is_ok() {
        return SettleResult::Refused {
            reason: verify.reason().unwrap_or(SettleReason::InvalidChallenge),
            challenge: Some(challenge),
        };
    }

    let claimed = match store.claim_once(&nonce, cfg.audit_ttl_seconds) {
        Ok(claimed) => claimed,
        Err(_) => {
            return SettleResult::Refused {
                reason: SettleReason::StoreUnavailable,
                challenge: Some(challenge),
            }
        }
    };
    if !claimed {
        // Only a false from a store that answered is a lost race; an outage
        // came back as Err above.
        return SettleResult::Refused {
            reason: SettleReason::ClaimLost,
            challenge: Some(challenge),
        };
    }

    let granted = match ledger.add(&challenge.api_key_id, challenge.calls) {
        Ok(granted) => granted,
        Err(_) => {
            // Money already moved at the provider. Release the claim so a retry
            // can still grant instead of losing the payment behind a marker.
            let _ = store.release_claim(&nonce);
            return SettleResult::Refused {
                reason: SettleReason::GrantFailed,
                challenge: Some(challenge),
            };
        }
    };

    let patch = ChallengePatch {
        paid: Some(true),
        settled_transaction_id: Some(event.transaction_id.clone()),
    };
    // Credits are granted and the claim holds; the audit flag is best effort.
    let _ = store.patch(&nonce, &patch, cfg.audit_ttl_seconds);

    clear_outstanding(store, &challenge.api_key_id, &nonce, cfg.audit_ttl_seconds);

    SettleResult::Settled { granted, challenge }
}
