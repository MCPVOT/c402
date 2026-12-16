mod common;

use c402::discovery::{
    build_discovery_document, describe_payment_status, DiscoveryOptions, PaymentState,
    C402_PROTOCOL_VERSION,
};
use c402::http::{
    build_402_body, build_challenge_payload, encode_challenge_header, parse_challenge_header,
    ChallengePayloadOptions, Headers,
};
use c402::types::{ChallengeStore, StoreError};
use c402::wompi::{
    build_challenge_reference, build_checkout_url, compute_event_checksum, is_approved_status,
    is_valid_nonce, parse_nonce_from_reference, parse_wompi_event, verify_event_checksum,
    CheckoutUrlOptions,
};
use c402::MemoryStore;
use common::{challenge, iso_from_now};
use serde_json::json;
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------- Wompi

#[test]
fn checksum_is_sha256_of_raw_body_plus_secret() {
    let body = r#"{"event":"transaction.updated","data":{"transaction":{"id":"tx-1"}}}"#;
    let secret = "events-secret";
    let expected = {
        let mut h = Sha256::new();
        h.update(body.as_bytes());
        h.update(secret.as_bytes());
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let checksum = compute_event_checksum(body, secret);
    assert_eq!(checksum, expected);
    assert_eq!(checksum.len(), 64);
    assert!(verify_event_checksum(body, Some(&checksum), secret));
    // Uppercase hex must be accepted too.
    assert!(verify_event_checksum(
        body,
        Some(&checksum.to_uppercase()),
        secret
    ));
}

#[test]
fn rejects_a_bad_or_missing_checksum_and_a_tampered_body() {
    let body = r#"{"a":1}"#;
    let secret = "events-secret";
    let checksum = compute_event_checksum(body, secret);
    assert!(!verify_event_checksum(body, None, secret));
    assert!(!verify_event_checksum(body, Some(""), secret));
    assert!(!verify_event_checksum(body, Some("zz"), secret));
    assert!(
        !verify_event_checksum(body, Some("ab"), secret),
        "too short"
    );
    assert!(
        !verify_event_checksum(body, Some(&checksum), ""),
        "no secret"
    );
    assert!(
        !verify_event_checksum(r#"{"a":2}"#, Some(&checksum), secret),
        "tampered body"
    );
    assert!(!verify_event_checksum(body, Some(&"0".repeat(64)), secret));
}

#[test]
fn nonce_charset_and_reference_round_trip() {
    let nonce = "b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55";
    assert!(is_valid_nonce(nonce));
    assert!(is_valid_nonce("abcdefgh")); // 8 is the floor
    assert!(is_valid_nonce(&"a".repeat(128))); // 128 is the ceiling
    assert!(!is_valid_nonce("abcdefg")); // 7
    assert!(!is_valid_nonce(&"a".repeat(129)));
    assert!(!is_valid_nonce("has/slash"));
    assert!(!is_valid_nonce("has space"));
    assert!(!is_valid_nonce("has.dot"));

    let reference = build_challenge_reference(nonce);
    assert_eq!(reference, format!("c402_{nonce}"));
    assert_eq!(parse_nonce_from_reference(&reference), Some(nonce));
    assert_eq!(parse_nonce_from_reference("not-c402_x"), None);
    assert_eq!(parse_nonce_from_reference("c402_short"), None);
    assert_eq!(parse_nonce_from_reference("c402_a/b/c/d/e/f"), None);
}

#[test]
fn parses_a_wompi_transaction_event() {
    let payload = json!({
        "event": {"type": "transaction.updated", "timestamp": 1756000000},
        "data": {"transaction": {
            "id": "tx-1",
            "status": "APPROVED",
            "reference": "c402_b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55",
            "amount_in_cents": 250000,
            "currency": "COP"
        }}
    });
    let event = parse_wompi_event(&payload).expect("parses");
    assert_eq!(event.transaction_id, "tx-1");
    assert_eq!(event.status, "APPROVED");
    assert_eq!(event.amount_in_cents, 250_000);
    assert_eq!(event.currency, "COP");

    // Missing id, missing reference, or a non-integer amount is not an event.
    assert!(
        parse_wompi_event(&json!({"data": {"transaction": {"reference": "c402_x"}}})).is_none()
    );
    assert!(parse_wompi_event(&json!({"data": {}})).is_none());
    let mut bad_amount = payload.clone();
    bad_amount["data"]["transaction"]["amount_in_cents"] = json!(2500.5);
    assert!(parse_wompi_event(&bad_amount).is_none());
}

#[test]
fn approved_status_covers_approved_and_completed_only() {
    assert!(is_approved_status("APPROVED"));
    assert!(is_approved_status("COMPLETED"));
    assert!(!is_approved_status("DECLINED"));
    assert!(!is_approved_status("approved"));
    assert!(!is_approved_status(""));
}

#[test]
fn checkout_url_carries_centavos_and_an_encoded_redirect() {
    let url = build_checkout_url(&CheckoutUrlOptions {
        public_key: "pub_test_123".to_string(),
        amount_cents: 250_000,
        reference: build_challenge_reference("b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55"),
        redirect_url: "https://api.example.com/paid?ok=1&x=2".to_string(),
        currency: None,
    });
    assert!(url.starts_with("https://checkout.wompi.co/p/?"));
    assert!(url.contains("public-key=pub_test_123"));
    assert!(url.contains("currency=COP"));
    assert!(url.contains("amount-in-cents=250000"));
    assert!(url.contains("reference=c402_b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55"));
    assert!(
        url.contains("redirect-url=https%3A%2F%2Fapi.example.com%2Fpaid%3Fok%3D1%26x%3D2"),
        "redirect must be percent-encoded: {url}"
    );
}

// ---------------------------------------------------------------- HTTP

#[test]
fn challenge_payload_round_trips_through_the_header() {
    let c = challenge("b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55");
    let payload = build_challenge_payload(
        &c,
        "https://checkout.wompi.co/p/?x=1",
        &ChallengePayloadOptions {
            status_url: Some("/c402/status/b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55".to_string()),
            version: None,
        },
    );
    assert_eq!(payload.version, C402_PROTOCOL_VERSION);
    assert_eq!(payload.amount_cents, c.amount_cents);
    assert_eq!(
        payload.status_url.as_deref(),
        Some("/c402/status/b3f1c9e2-9a4d-4f61-8b3a-9f1e0d7c2a55")
    );

    let header = encode_challenge_header(&payload);
    assert!(header.contains("\"amountCents\""));
    let parsed = parse_challenge_header(Some(&header)).expect("parses");
    assert_eq!(parsed, payload);
}

#[test]
fn parse_challenge_header_refuses_a_foreign_major_version() {
    let c = challenge("nonce-0001");
    let mut payload = build_challenge_payload(
        &c,
        "https://pay.example/1",
        &ChallengePayloadOptions::default(),
    );
    assert!(parse_challenge_header(Some(&encode_challenge_header(&payload))).is_some());

    payload.version = "3.0".to_string();
    assert!(parse_challenge_header(Some(&encode_challenge_header(&payload))).is_none());

    payload.version = "2.9".to_string();
    assert!(parse_challenge_header(Some(&encode_challenge_header(&payload))).is_some());
}

#[test]
fn parse_challenge_header_rejects_malformed_input() {
    assert!(parse_challenge_header(None).is_none());
    assert!(parse_challenge_header(Some("")).is_none());
    assert!(parse_challenge_header(Some("not json")).is_none());
    assert!(parse_challenge_header(Some("[]")).is_none());
    // amountCents must be an integer, not a string or a float
    let bad = json!({
        "nonce": "n", "amountCents": "250000", "currency": "COP",
        "calls": 50, "expiresAt": "2026-08-24T21:30:00.000Z", "paymentUrl": "https://x"
    });
    assert!(parse_challenge_header(Some(&bad.to_string())).is_none());
    // missing required field
    let missing = json!({"nonce": "n", "amountCents": 250000, "currency": "COP"});
    assert!(parse_challenge_header(Some(&missing.to_string())).is_none());
    // a 2.0 payload without a version field is still accepted
    let no_version = json!({
        "nonce": "n-0001", "amountCents": 250000, "currency": "COP",
        "calls": 50, "expiresAt": "2026-08-24T21:30:00.000Z", "paymentUrl": "https://x"
    });
    let parsed = parse_challenge_header(Some(&no_version.to_string())).expect("2.0 payload");
    assert_eq!(parsed.version, "");
}

#[test]
fn error_body_shape_and_header_names_are_stable() {
    assert_eq!(Headers::CHALLENGE, "X-402-Challenge");
    assert_eq!(Headers::PAYMENT_ID, "X-402-Payment-Id");
    assert_eq!(Headers::VERSION, "X-402-Version");
    assert_eq!(Headers::RETRY_AFTER, "Retry-After");

    let c = challenge("nonce-0001");
    let payload = build_challenge_payload(&c, "https://x", &ChallengePayloadOptions::default());
    let body = build_402_body(&payload, "Payment required.");
    assert_eq!(body["error"], "payment_required");
    assert_eq!(body["message"], "Payment required.");
    assert_eq!(body["c402"]["nonce"], "nonce-0001");
    assert_eq!(body["c402"]["amountCents"], 2500);
}

// ---------------------------------------------------------------- Discovery

#[test]
fn discovery_document_advertises_the_protocol_surface() {
    let doc = build_discovery_document(&DiscoveryOptions::default());
    assert_eq!(doc.protocol, "c402");
    assert_eq!(doc.version, "2.2");
    assert_eq!(doc.currency, "COP");
    assert_eq!(doc.challenge.header, "X-402-Challenge");
    assert_eq!(doc.challenge.ttl_seconds, 1800);
    assert_eq!(doc.challenge.redemption_grace_seconds, 86_400);
    assert_eq!(doc.challenge.max_outstanding_per_key, 20);
    assert_eq!(doc.settlement.grace_seconds, 86_400);
    assert_eq!(doc.settlement.claim, "SET NX");
    assert_eq!(
        doc.settlement.settleable_statuses,
        vec!["APPROVED", "COMPLETED"]
    );
    assert_eq!(doc.endpoints.discovery, "/.well-known/c402.json");
    assert_eq!(doc.endpoints.status, "/c402/status/{nonce}");
    assert!(doc.rails.iter().any(|r| r == "wompi"));
    assert!(doc.rails.iter().any(|r| r == "bancolombia_transfer"));
    assert!(!doc.receipt.supported);
    assert!(doc.receipt.algorithm.is_none());

    let with_receipts = build_discovery_document(&DiscoveryOptions {
        receipt_supported: true,
        ..Default::default()
    });
    assert!(with_receipts.receipt.supported);
    assert_eq!(
        with_receipts.receipt.algorithm.as_deref(),
        Some("HMAC-SHA256")
    );
    assert_eq!(
        with_receipts.receipt.version.as_deref(),
        Some("c402-receipt-v1")
    );
}

#[test]
fn status_projection_covers_unknown_pending_expired_paid() {
    let unknown = describe_payment_status(None, Some(1_000));
    assert_eq!(unknown.status, PaymentState::Unknown.as_str());
    assert_eq!(unknown.nonce, None);
    assert_eq!(unknown.amount_cents, None);

    let pending = challenge("nonce-0001");
    let status = describe_payment_status(Some(&pending), None);
    assert_eq!(status.status, "pending");
    assert_eq!(status.nonce.as_deref(), Some("nonce-0001"));
    assert_eq!(status.amount_cents, Some(2500));

    let expired = c402::Challenge {
        expires_at: iso_from_now(-3600),
        ..challenge("nonce-0002")
    };
    assert_eq!(
        describe_payment_status(Some(&expired), None).status,
        "expired"
    );

    // paid survives expiry: the money moved
    let paid = c402::Challenge {
        paid: true,
        settled_transaction_id: Some("tx-9".to_string()),
        expires_at: iso_from_now(-3600),
        ..challenge("nonce-0003")
    };
    let status = describe_payment_status(Some(&paid), None);
    assert_eq!(status.status, "paid");
    assert_eq!(status.transaction_id.as_deref(), Some("tx-9"));
}

// ---------------------------------------------------------------- MemoryStore

#[test]
fn memory_store_conformance() {
    let store = MemoryStore::new();

    // put refuses a duplicate nonce
    store.put(&challenge("nonce-0001"), 600).unwrap();
    let err: Result<(), StoreError> = store.put(&challenge("nonce-0001"), 600);
    assert!(matches!(err, Err(StoreError(ref msg)) if msg.contains("already exists")));

    // expiry is enforced on read
    store.put(&challenge("nonce-0002"), 0).unwrap();
    assert!(store.get("nonce-0002").unwrap().is_none());

    // release_claim is idempotent
    assert!(store.claim_once("nonce-0001", 600).unwrap());
    assert!(!store.claim_once("nonce-0001", 600).unwrap());
    store.release_claim("nonce-0001").unwrap();
    store.release_claim("nonce-0001").unwrap();
    assert!(store.claim_once("nonce-0001", 600).unwrap());

    // counters and JSON round-trip
    assert_eq!(store.incr("c402:credits:key-1", 5, 60).unwrap(), 5);
    assert_eq!(store.incr("c402:credits:key-1", -2, 60).unwrap(), 3);
    assert_eq!(store.get_number("c402:credits:key-1").unwrap(), Some(3));
    assert_eq!(store.get_number("missing").unwrap(), None);

    let value = json!({"a": 1});
    store
        .set_json("c402:outstanding:key-1", &value, 60)
        .unwrap();
    assert_eq!(
        store.get_json("c402:outstanding:key-1").unwrap(),
        Some(value)
    );
    assert_eq!(store.get_json("missing").unwrap(), None);
}

#[test]
fn patch_only_touches_live_challenges() {
    let store = MemoryStore::new();
    let patch = c402::types::ChallengePatch {
        paid: Some(true),
        settled_transaction_id: Some("tx-7".to_string()),
    };
    store.patch("does-not-exist", &patch, 600).unwrap();

    store.put(&challenge("nonce-0001"), 600).unwrap();
    store.patch("nonce-0001", &patch, 600).unwrap();
    let stored = store.get("nonce-0001").unwrap().unwrap();
    assert!(stored.paid);
    assert_eq!(stored.settled_transaction_id.as_deref(), Some("tx-7"));
}
