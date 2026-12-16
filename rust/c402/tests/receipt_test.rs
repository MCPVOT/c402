mod common;

use c402::receipt::{
    hash_api_key, normalize_receipt_text, parse_receipt_text, receipt_signing_input, sign_receipt,
    sign_receipt_payload, verify_receipt, verify_receipt_text, Receipt, ReceiptFailure,
    ReceiptPayload, RECEIPT_VERSION,
};
use common::{challenge, event};

/// CROSS-LANGUAGE VECTOR.
/// These exact bytes are asserted again by `tests/receipt.test.ts` (TypeScript)
/// and `rust/c402-verify/tests/vector.rs`. If any side changes the canonical
/// form, the suites fail together.
const SECRET: &str = "test-secret-0123456789";
const VECTOR_SIG: &str = "35c7221a55287b72eef382b4b439f24af400c5e5c531c4c4a925032627e44d14";

fn vector() -> ReceiptPayload {
    ReceiptPayload {
        nonce: "b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55".to_string(),
        key_hash: "be2974546978e3739e6d6da85c4be9f334ce32df2b9fd4b6ff1b55c0d57e9d44".to_string(),
        amount_cents: 250_000,
        currency: "COP".to_string(),
        calls: 50,
        transaction_id: "tx-001".to_string(),
        paid_at: "2026-08-24T21:00:00.000Z".to_string(),
        expires_at: "2026-08-24T21:30:00.000Z".to_string(),
    }
}

fn vector_receipt() -> Receipt {
    Receipt {
        v: RECEIPT_VERSION.to_string(),
        payload: vector(),
        sig: VECTOR_SIG.to_string(),
    }
}

#[test]
fn canonical_form_is_line_oriented_and_matches_the_other_languages() {
    let input = receipt_signing_input(&vector());
    assert!(input.starts_with("c402-receipt-v1\nnonce="));
    assert!(input.ends_with("expiresAt=2026-08-24T21:30:00.000Z"));
    assert!(!input.ends_with('\n'), "no trailing newline");
    assert_eq!(
        sign_receipt_payload(&vector(), SECRET).unwrap(),
        VECTOR_SIG,
        "the TypeScript issuer and the Rust crate must produce the same signature"
    );
}

#[test]
fn hashes_the_api_key_id_rather_than_carrying_the_key() {
    assert_eq!(hash_api_key("key-1"), vector().key_hash);
    assert_ne!(hash_api_key("key-2"), vector().key_hash);
}

#[test]
fn verifies_the_vector_and_rejects_a_changed_digit() {
    assert_eq!(
        verify_receipt(&vector_receipt(), SECRET.as_bytes(), None),
        Ok(())
    );

    let mut tampered = vector_receipt();
    tampered.payload.amount_cents += 1;
    assert_eq!(
        verify_receipt(&tampered, SECRET.as_bytes(), None),
        Err(ReceiptFailure::BadSignature)
    );

    let mut bad_sig = vector_receipt();
    bad_sig.sig = "0".repeat(64);
    assert_eq!(
        verify_receipt(&bad_sig, SECRET.as_bytes(), None),
        Err(ReceiptFailure::BadSignature)
    );

    assert_eq!(
        verify_receipt(&vector_receipt(), b"wrong-secret", None),
        Err(ReceiptFailure::BadSignature)
    );
}

#[test]
fn rejects_unknown_version_tags_and_malformed_shapes() {
    let mut wrong_version = vector_receipt();
    wrong_version.v = "c402-receipt-v2".to_string();
    assert_eq!(
        verify_receipt(&wrong_version, SECRET.as_bytes(), None),
        Err(ReceiptFailure::BadVersion)
    );

    let mut empty_nonce = vector_receipt();
    empty_nonce.payload.nonce = String::new();
    assert_eq!(
        verify_receipt(&empty_nonce, SECRET.as_bytes(), None),
        Err(ReceiptFailure::Malformed)
    );

    let mut short_sig = vector_receipt();
    short_sig.sig = "abc".to_string();
    assert_eq!(
        verify_receipt(&short_sig, SECRET.as_bytes(), None),
        Err(ReceiptFailure::Malformed)
    );

    let mut bad_key_hash = vector_receipt();
    bad_key_hash.payload.key_hash = "not-hex".to_string();
    assert_eq!(
        verify_receipt(&bad_key_hash, SECRET.as_bytes(), None),
        Err(ReceiptFailure::Malformed)
    );

    assert_eq!(
        verify_receipt(&vector_receipt(), b"", None),
        Err(ReceiptFailure::Malformed),
        "an empty secret never verifies anything"
    );
}

#[test]
fn refuses_a_receipt_dated_in_the_future_when_a_clock_is_given() {
    let paid_at_ms = chrono::DateTime::parse_from_rfc3339(&vector().paid_at)
        .unwrap()
        .timestamp_millis();
    // 2 minutes before paidAt: the receipt claims to come from the future.
    assert_eq!(
        verify_receipt(
            &vector_receipt(),
            SECRET.as_bytes(),
            Some(paid_at_ms - 120_000)
        ),
        Err(ReceiptFailure::Malformed)
    );
    // 30 s of skew is tolerated.
    assert!(verify_receipt(
        &vector_receipt(),
        SECRET.as_bytes(),
        Some(paid_at_ms - 30_000)
    )
    .is_ok());
}

#[test]
fn signs_a_settled_challenge_and_verifies_it_back() {
    let c = challenge("b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55");
    let e = event("b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55");
    let receipt = sign_receipt(&c, &e, SECRET, Some("2026-08-24T21:00:00.000Z")).unwrap();
    assert_eq!(receipt.v, RECEIPT_VERSION);
    assert_eq!(receipt.payload.key_hash, hash_api_key("key-1"));
    assert_eq!(receipt.payload.transaction_id, "tx-1");
    assert!(verify_receipt(&receipt, SECRET.as_bytes(), None).is_ok());

    // An empty secret cannot sign.
    assert!(sign_receipt(&c, &e, "", None).is_err());
}

#[test]
fn text_form_round_trips_and_tolerates_crlf_and_bom() {
    let canonical = receipt_signing_input(&vector());
    let lf = format!("{canonical}\nsig={VECTOR_SIG}\n");
    assert!(verify_receipt_text(&lf, SECRET.as_bytes(), None).is_ok());

    let crlf = format!(
        "{}\r\nsig={VECTOR_SIG}\r\n",
        canonical.replace('\n', "\r\n")
    );
    assert!(verify_receipt_text(&crlf, SECRET.as_bytes(), None).is_ok());

    let bom = format!("\u{feff}{canonical}\nsig={VECTOR_SIG}\n");
    assert!(verify_receipt_text(&bom, SECRET.as_bytes(), None).is_ok());

    let mut tampered = canonical.replace("amountCents=250000", "amountCents=250001");
    tampered.push_str(&format!("\nsig={VECTOR_SIG}"));
    assert_eq!(
        verify_receipt_text(&tampered, SECRET.as_bytes(), None),
        Err(ReceiptFailure::BadSignature)
    );
}

#[test]
fn normalize_trims_a_trailing_newline_and_removes_a_bom() {
    assert_eq!(
        normalize_receipt_text("\u{feff}c402-receipt-v1\r\nnonce=x\r\n"),
        "c402-receipt-v1\nnonce=x"
    );
}

#[test]
fn parse_text_rejects_a_missing_sig_line_or_field() {
    assert!(parse_receipt_text("c402-receipt-v1\nnonce=x").is_none());
    let canonical = receipt_signing_input(&vector());
    assert!(parse_receipt_text(&canonical).is_none(), "no sig line");
    let missing_field = "c402-receipt-v1\nnonce=x\nsig=00";
    assert!(parse_receipt_text(missing_field).is_none());
    let wrong_first_line = format!("c402-receipt-v9\nnonce=x\nsig={VECTOR_SIG}");
    assert!(parse_receipt_text(&wrong_first_line).is_none());

    let parsed = parse_receipt_text(&format!("{canonical}\nsig={VECTOR_SIG}\n")).expect("parses");
    assert_eq!(parsed.sig, VECTOR_SIG);
    assert_eq!(parsed.payload, vector());
}
