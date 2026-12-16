//! `X-402-*` headers and the challenge payload carried in the 402 response.

use crate::discovery::C402_PROTOCOL_VERSION;
use crate::types::Challenge;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Header names used by the protocol.
pub struct Headers;

impl Headers {
    pub const CHALLENGE: &'static str = "X-402-Challenge";
    pub const PAYMENT_ID: &'static str = "X-402-Payment-Id";
    pub const VERSION: &'static str = "X-402-Version";
    pub const RETRY_AFTER: &'static str = "Retry-After";
}

/// The JSON payload carried in the `X-402-Challenge` header and the 402 body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChallengePayload {
    /// Protocol version, so a client can refuse a challenge it cannot parse.
    /// Absent in 2.0 payloads; those are still accepted.
    #[serde(default)]
    pub version: String,
    pub nonce: String,
    pub amount_cents: i64,
    pub currency: String,
    pub calls: i64,
    pub expires_at: String,
    pub payment_url: String,
    /// Where to poll a started payment. Optional: not every deployment serves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_url: Option<String>,
}

/// Options for [`build_challenge_payload`].
#[derive(Debug, Clone, Default)]
pub struct ChallengePayloadOptions {
    pub status_url: Option<String>,
    pub version: Option<String>,
}

/// Build the payload from a challenge and its checkout URL.
pub fn build_challenge_payload(
    challenge: &Challenge,
    payment_url: &str,
    opts: &ChallengePayloadOptions,
) -> ChallengePayload {
    ChallengePayload {
        version: opts
            .version
            .clone()
            .unwrap_or_else(|| C402_PROTOCOL_VERSION.to_string()),
        nonce: challenge.nonce.clone(),
        amount_cents: challenge.amount_cents,
        currency: challenge.currency.clone(),
        calls: challenge.calls,
        expires_at: challenge.expires_at.clone(),
        payment_url: payment_url.to_string(),
        status_url: opts.status_url.clone(),
    }
}

/// Serialise compactly for a header value.
pub fn encode_challenge_header(payload: &ChallengePayload) -> String {
    serde_json::to_string(payload).expect("challenge payload is always serialisable")
}

/// Parse and validate a challenge header. Returns `None` when malformed.
///
/// A payload that names a different MAJOR version is refused rather than
/// guessed at; a payload without `version` is accepted as 2.0 and kept
/// version-less.
pub fn parse_challenge_header(raw: Option<&str>) -> Option<ChallengePayload> {
    let raw = raw?;
    if raw.is_empty() {
        return None;
    }
    let value: Value = serde_json::from_str(raw).ok()?;
    let object = value.as_object()?;

    if !object.get("nonce")?.is_string() {
        return None;
    }
    if !object.get("amountCents")?.is_i64() {
        return None;
    }
    if !object.get("currency")?.is_string() {
        return None;
    }
    if let Some(version) = object.get("version") {
        let version = version.as_str()?;
        let major = version.split('.').next().unwrap_or_default();
        let expected_major = C402_PROTOCOL_VERSION.split('.').next().unwrap_or_default();
        if major != expected_major {
            return None;
        }
    }

    serde_json::from_value::<ChallengePayload>(value).ok()
}

/// Standard 402 response body.
pub fn build_402_body(payload: &ChallengePayload, message: &str) -> Value {
    json!({
        "error": "payment_required",
        "message": message,
        "c402": payload,
    })
}
