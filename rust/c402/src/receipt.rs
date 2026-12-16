//! c402 P5 - signed payment receipts.
//!
//! The signing input is a line-oriented canonical form, not JSON: JSON has
//! several equally valid encodings and a signature that disagrees between two
//! languages because of serialisation is worse than no signature. Every field
//! is on its own `name=value` line, the first line is the version tag, and
//! there is no trailing newline.
//!
//! The canonical form is byte-identical to `src/receipt.ts` and
//! `rust/c402-verify`: both suites assert the same vector.

use crate::clock::{now_ms, parse_rfc3339_ms};
use crate::types::{Challenge, SettlementEvent};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The only receipt format this crate produces or verifies.
pub const RECEIPT_VERSION: &str = "c402-receipt-v1";

type HmacSha256 = Hmac<Sha256>;

/// The signed fields of a receipt. `v` and `sig` are not part of the signing input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptPayload {
    pub nonce: String,
    /// sha256 hex of the API key id. Never the key itself.
    pub key_hash: String,
    pub amount_cents: i64,
    pub currency: String,
    pub calls: i64,
    pub transaction_id: String,
    pub paid_at: String,
    pub expires_at: String,
}

/// A signed receipt as returned to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub v: String,
    #[serde(flatten)]
    pub payload: ReceiptPayload,
    pub sig: String,
}

/// Why a receipt failed verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptFailure {
    /// The `v` tag is not `c402-receipt-v1`.
    BadVersion,
    /// A field is missing, empty or shaped wrong, or the signature is not 64 hex.
    Malformed,
    /// The HMAC did not match the canonical input.
    BadSignature,
}

impl ReceiptFailure {
    pub fn as_str(self) -> &'static str {
        match self {
            ReceiptFailure::BadVersion => "bad_version",
            ReceiptFailure::Malformed => "malformed",
            ReceiptFailure::BadSignature => "bad_signature",
        }
    }
}

impl std::fmt::Display for ReceiptFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::error::Error for ReceiptFailure {}

/// Why a receipt could not be signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptError {
    /// The receipt secret was empty.
    EmptySecret,
}

impl std::fmt::Display for ReceiptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReceiptError::EmptySecret => write!(f, "c402: receipt secret is required"),
        }
    }
}

impl std::error::Error for ReceiptError {}

/// sha256 hex of an API key id, the only key material a receipt carries.
pub fn hash_api_key(api_key_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(api_key_id.as_bytes());
    hex_encode(&hasher.finalize())
}

/// Canonical, language-neutral signing input. Keep byte-identical across ports.
pub fn receipt_signing_input(payload: &ReceiptPayload) -> String {
    [
        RECEIPT_VERSION.to_string(),
        format!("nonce={}", payload.nonce),
        format!("keyHash={}", payload.key_hash),
        format!("amountCents={}", payload.amount_cents),
        format!("currency={}", payload.currency.to_uppercase()),
        format!("calls={}", payload.calls),
        format!("transactionId={}", payload.transaction_id),
        format!("paidAt={}", payload.paid_at),
        format!("expiresAt={}", payload.expires_at),
    ]
    .join("\n")
}

/// Lowercase hex HMAC-SHA256 of the canonical signing input.
pub fn sign_receipt_payload(
    payload: &ReceiptPayload,
    secret: &str,
) -> Result<String, ReceiptError> {
    if secret.is_empty() {
        return Err(ReceiptError::EmptySecret);
    }
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(receipt_signing_input(payload).as_bytes());
    Ok(hex_encode(&mac.finalize().into_bytes()))
}

/// Sign a settled challenge. Call this once, after the grant is durable: a
/// receipt is a claim about the past and cannot be unsigned.
pub fn sign_receipt(
    challenge: &Challenge,
    event: &SettlementEvent,
    secret: &str,
    paid_at: Option<&str>,
) -> Result<Receipt, ReceiptError> {
    let payload = ReceiptPayload {
        nonce: challenge.nonce.clone(),
        key_hash: hash_api_key(&challenge.api_key_id),
        amount_cents: challenge.amount_cents,
        currency: challenge.currency.clone(),
        calls: challenge.calls,
        transaction_id: event.transaction_id.clone(),
        paid_at: paid_at
            .map(|s| s.to_string())
            .unwrap_or_else(|| crate::clock::format_rfc3339_ms(now_ms())),
        expires_at: challenge.expires_at.clone(),
    };
    let sig = sign_receipt_payload(&payload, secret)?;
    Ok(Receipt {
        v: RECEIPT_VERSION.to_string(),
        payload,
        sig,
    })
}

/// Verify a receipt offline: shape, version, then constant-time signature check.
///
/// `now_ms_value` is optional and deliberately not used to reject receipts by
/// default; a receipt is proof of a past settlement. When supplied, a `paidAt`
/// more than 60 s in the future is rejected (a receipt cannot come from the
/// future; the skew allowance is for distributed issuers).
pub fn verify_receipt(
    receipt: &Receipt,
    secret: &[u8],
    now_ms_value: Option<i64>,
) -> Result<(), ReceiptFailure> {
    if secret.is_empty() {
        return Err(ReceiptFailure::Malformed);
    }
    if receipt.v != RECEIPT_VERSION {
        return Err(ReceiptFailure::BadVersion);
    }

    let p = &receipt.payload;
    let shape_ok = !p.nonce.is_empty()
        && p.key_hash.len() == 64
        && p.key_hash.bytes().all(|b| b.is_ascii_hexdigit())
        && p.amount_cents > 0
        && !p.currency.is_empty()
        && p.calls > 0
        && !p.transaction_id.is_empty()
        && parse_rfc3339_ms(&p.paid_at).is_some()
        && parse_rfc3339_ms(&p.expires_at).is_some()
        && receipt.sig.len() == 64
        && receipt.sig.bytes().all(|b| b.is_ascii_hexdigit());
    if !shape_ok {
        return Err(ReceiptFailure::Malformed);
    }

    if let Some(now) = now_ms_value {
        if let Some(paid_at) = parse_rfc3339_ms(&p.paid_at) {
            if paid_at > now + 60_000 {
                return Err(ReceiptFailure::Malformed);
            }
        }
    }

    let input = receipt_signing_input(p);
    verify_canonical(&input, &receipt.sig, secret)
}

fn verify_canonical(input: &str, signature_hex: &str, secret: &[u8]) -> Result<(), ReceiptFailure> {
    let Some(signature) = hex_decode(signature_hex) else {
        return Err(ReceiptFailure::Malformed);
    };
    if signature.len() != 32 {
        return Err(ReceiptFailure::Malformed);
    }
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(input.as_bytes());
    mac.verify_slice(&signature)
        .map_err(|_| ReceiptFailure::BadSignature)
}

/// Normalise receipt text read from a file, a header or a log line.
///
/// The canonical form is LF-only. Windows editors, PowerShell redirection and
/// `core.autocrlf=true` all produce CRLF, and a UTF-8 BOM is common on Windows.
/// Without this, a valid receipt fails for a reason that has nothing to do with
/// the signature.
pub fn normalize_receipt_text(text: &str) -> String {
    let without_bom = text.strip_prefix('\u{feff}').unwrap_or(text);
    without_bom
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_end_matches('\n')
        .to_string()
}

/// Parsed text form: the canonical lines run until the final `sig=<hex>` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedReceiptText {
    pub payload: ReceiptPayload,
    pub sig: String,
    /// The canonical input exactly as it appeared in the text.
    pub input: String,
}

/// Parse the text form. Returns `None` when the shape is wrong; signature
/// validity is a separate step.
pub fn parse_receipt_text(text: &str) -> Option<ParsedReceiptText> {
    let normalized = normalize_receipt_text(text);
    let (input, sig_line) = normalized.rsplit_once('\n')?;
    let sig = sig_line.strip_prefix("sig=")?.trim().to_string();

    let mut lines = input.split('\n');
    let mut first = lines.next()?;
    first = first.strip_prefix('\u{feff}').unwrap_or(first);
    if first != RECEIPT_VERSION {
        return None;
    }

    let mut fields = std::collections::HashMap::new();
    for line in lines {
        let (key, value) = line.split_once('=')?;
        if key.is_empty() {
            return None;
        }
        fields.insert(key.to_string(), value.to_string());
    }

    let payload = ReceiptPayload {
        nonce: fields.get("nonce")?.clone(),
        key_hash: fields.get("keyHash")?.clone(),
        amount_cents: fields.get("amountCents")?.parse().ok()?,
        currency: fields.get("currency")?.clone(),
        calls: fields.get("calls")?.parse().ok()?,
        transaction_id: fields.get("transactionId")?.clone(),
        paid_at: fields.get("paidAt")?.clone(),
        expires_at: fields.get("expiresAt")?.clone(),
    };
    Some(ParsedReceiptText {
        payload,
        sig,
        input: input.to_string(),
    })
}

/// Verify a receipt in its text form, tolerating CRLF and a UTF-8 BOM.
pub fn verify_receipt_text(
    text: &str,
    secret: &[u8],
    now_ms_value: Option<i64>,
) -> Result<(), ReceiptFailure> {
    let Some(parsed) = parse_receipt_text(text) else {
        return Err(ReceiptFailure::Malformed);
    };
    let receipt = Receipt {
        v: RECEIPT_VERSION.to_string(),
        payload: parsed.payload,
        sig: parsed.sig,
    };
    verify_receipt(&receipt, secret, now_ms_value)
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
