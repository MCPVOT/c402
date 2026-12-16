//! Wompi provider: checksum verification over the raw body, event parsing,
//! reference handling and checkout URL construction.

use crate::types::SettlementEvent;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Header that carries the Wompi event checksum.
pub const WOMPI_CHECKSUM_HEADER: &str = "x-event-checksum";

/// c402 challenge references are `c402_<nonce>`.
pub const REFERENCE_PREFIX: &str = "c402_";

/// Settleable statuses as a constant, for provider-agnostic callers.
pub const SETTLEABLE_STATUSES: &[&str] = &["APPROVED", "COMPLETED"];

/// `SHA-256(raw_body + events_secret)` as lowercase hex.
pub fn compute_event_checksum(raw_body: &str, events_secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw_body.as_bytes());
    hasher.update(events_secret.as_bytes());
    hex_encode(&hasher.finalize())
}

/// Verify the Wompi event checksum over the RAW request body.
///
/// Constant-time comparison; returns false for any malformed input.
pub fn verify_event_checksum(raw_body: &str, checksum: Option<&str>, events_secret: &str) -> bool {
    let Some(checksum) = checksum else {
        return false;
    };
    if checksum.is_empty() || events_secret.is_empty() {
        return false;
    }
    let Some(given) = hex_decode(checksum) else {
        return false;
    };
    if given.len() != 32 {
        return false;
    }
    let expected = hex_decode(&compute_event_checksum(raw_body, events_secret))
        .expect("sha256 hex always decodes");
    constant_time_eq(&given, &expected)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Nonce charset. Nonces travel through provider references and become store
/// keys, so anything outside this set is rejected rather than sanitised: a
/// rejected nonce is an unknown challenge, a sanitised one could collide.
pub fn is_valid_nonce(nonce: &str) -> bool {
    let bytes = nonce.as_bytes();
    (8..=128).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
}

/// Build the provider reference for a challenge: `c402_<nonce>`.
pub fn build_challenge_reference(nonce: &str) -> String {
    format!("{REFERENCE_PREFIX}{nonce}")
}

/// Extract the nonce from any provider reference, or `None` when the reference
/// is not a c402 challenge.
pub fn parse_nonce_from_reference(reference: &str) -> Option<&str> {
    let nonce = reference.strip_prefix(REFERENCE_PREFIX)?;
    if is_valid_nonce(nonce) {
        Some(nonce)
    } else {
        None
    }
}

/// True when the provider status means the money moved.
pub fn is_approved_status(status: &str) -> bool {
    status == "APPROVED" || status == "COMPLETED"
}

/// Normalise a Wompi webhook payload into a c402 [`SettlementEvent`].
///
/// Returns `None` when the transaction id or reference is missing, or when the
/// amount is not an integer number of centavos.
pub fn parse_wompi_event(payload: &Value) -> Option<SettlementEvent> {
    let tx = payload.get("data")?.get("transaction")?;
    let id = tx.get("id")?.as_str()?;
    let reference = tx.get("reference")?.as_str()?;
    if id.is_empty() || reference.is_empty() {
        return None;
    }
    let amount_in_cents = tx.get("amount_in_cents")?.as_i64()?;
    Some(SettlementEvent {
        reference: reference.to_string(),
        status: tx
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        amount_in_cents,
        currency: tx
            .get("currency")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        transaction_id: id.to_string(),
    })
}

/// True when the event type is absent or is the transaction update c402 expects.
pub fn is_transaction_event(payload: &Value) -> bool {
    match payload
        .get("event")
        .and_then(|e| e.get("type"))
        .and_then(Value::as_str)
    {
        None => true,
        Some(kind) => kind == "transaction.updated",
    }
}

/// Parameters for [`build_checkout_url`].
#[derive(Debug, Clone)]
pub struct CheckoutUrlOptions {
    pub public_key: String,
    pub amount_cents: i64,
    pub reference: String,
    pub redirect_url: String,
    pub currency: Option<String>,
}

/// Build the Wompi Web Checkout URL for a challenge.
pub fn build_checkout_url(opts: &CheckoutUrlOptions) -> String {
    let currency = opts.currency.as_deref().unwrap_or("COP");
    let amount = opts.amount_cents.to_string();
    let query = [
        ("public-key", opts.public_key.as_str()),
        ("currency", currency),
        ("amount-in-cents", amount.as_str()),
        ("reference", opts.reference.as_str()),
        ("redirect-url", opts.redirect_url.as_str()),
    ]
    .iter()
    .map(|(k, v)| format!("{}={}", encode_query(k), encode_query(v)))
    .collect::<Vec<_>>()
    .join("&");
    format!("https://checkout.wompi.co/p/?{query}")
}

/// Percent-encode a query component (RFC 3986 unreserved set stays literal).
fn encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn hex_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(TABLE[(byte >> 4) as usize] as char);
        out.push(TABLE[(byte & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks(2) {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
