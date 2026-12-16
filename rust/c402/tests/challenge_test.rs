mod common;

use c402::challenge::{
    authorize_retry, create_challenge, CreateChallengeError, CreateChallengeOptions,
    RetryAuthorization,
};
use c402::types::{Challenge, ChallengeStore};
use c402::MemoryStore;
use common::{challenge, iso_from_now};

const NOW: i64 = 1_756_000_000_000; // fixed clock for deterministic expiry math

fn opts(now_ms: i64) -> CreateChallengeOptions {
    CreateChallengeOptions {
        now_ms: Some(now_ms),
        ..Default::default()
    }
}

#[test]
fn creates_a_uuid_nonce_bound_to_the_api_key() {
    let store = MemoryStore::new();
    let c = create_challenge(&store, "key-1", 250_000, 50, &opts(NOW)).expect("challenge");
    assert_eq!(c.api_key_id, "key-1");
    assert_eq!(c.amount_cents, 250_000);
    assert_eq!(c.calls, 50);
    assert_eq!(c.currency, "COP");
    assert!(!c.paid);
    assert_eq!(c.nonce.len(), 36, "uuid v4 string form");
    assert_eq!(c.nonce.matches('-').count(), 4);
    // 30 minute TTL
    let created = chrono::DateTime::parse_from_rfc3339(&c.created_at).unwrap();
    let expires = chrono::DateTime::parse_from_rfc3339(&c.expires_at).unwrap();
    assert_eq!((expires - created).num_seconds(), 1800);
    assert_eq!(store.get(&c.nonce).unwrap().unwrap().nonce, c.nonce);
}

#[test]
fn rejects_bad_amounts_and_call_counts() {
    let store = MemoryStore::new();
    assert_eq!(
        create_challenge(&store, "key-1", 0, 50, &opts(NOW)),
        Err(CreateChallengeError::InvalidAmount)
    );
    assert_eq!(
        create_challenge(&store, "key-1", -5, 50, &opts(NOW)),
        Err(CreateChallengeError::InvalidAmount)
    );
    assert_eq!(
        create_challenge(&store, "key-1", 250_000, 0, &opts(NOW)),
        Err(CreateChallengeError::InvalidCalls)
    );
}

#[test]
fn enforces_the_outstanding_cap_per_key() {
    let store = MemoryStore::new();
    let mut o = opts(NOW);
    o.max_outstanding_per_key = Some(3);
    for _ in 0..3 {
        create_challenge(&store, "key-1", 250_000, 50, &o).expect("under the cap");
    }
    match create_challenge(&store, "key-1", 250_000, 50, &o) {
        Err(CreateChallengeError::Limit(limit)) => {
            assert_eq!(limit.outstanding, 3);
            assert_eq!(limit.limit, 3);
        }
        other => panic!("expected the cap to refuse, got {other:?}"),
    }
    // Another key is unaffected.
    create_challenge(&store, "key-2", 250_000, 50, &o).expect("separate key");
}

#[test]
fn expired_challenges_stop_counting_toward_the_cap() {
    let store = MemoryStore::new();
    let mut o = opts(NOW);
    o.max_outstanding_per_key = Some(2);
    o.ttl_seconds = Some(60);
    create_challenge(&store, "key-1", 250_000, 50, &o).unwrap();
    create_challenge(&store, "key-1", 250_000, 50, &o).unwrap();
    // At NOW the cap is full.
    assert!(matches!(
        create_challenge(&store, "key-1", 250_000, 50, &o),
        Err(CreateChallengeError::Limit(_))
    ));
    // 61 s later every challenge has expired, so the key can buy again.
    let mut later = o.clone();
    later.now_ms = Some(NOW + 61_000);
    create_challenge(&store, "key-1", 250_000, 50, &later)
        .expect("expired challenges do not count");
}

#[test]
fn retry_requires_owner_paid_and_inside_the_redemption_window() {
    let paid = Challenge {
        paid: true,
        ..challenge("nonce-0001")
    };
    assert_eq!(
        authorize_retry(&paid, "key-1", None, None),
        RetryAuthorization::Ok
    );
    assert_eq!(
        authorize_retry(&paid, "key-2", None, None),
        RetryAuthorization::NotOwner
    );
    let unpaid = Challenge {
        paid: false,
        ..challenge("nonce-0002")
    };
    assert_eq!(
        authorize_retry(&unpaid, "key-1", None, None),
        RetryAuthorization::Unpaid
    );
}

#[test]
fn honours_a_retry_inside_the_grace_and_refuses_past_it() {
    let expires = chrono::DateTime::parse_from_rfc3339(&iso_from_now(0)).unwrap();
    let expires_ms = expires.timestamp_millis();
    let paid = Challenge {
        paid: true,
        expires_at: iso_from_now(0),
        ..challenge("nonce-0003")
    };
    // 23 h after expiry: inside the 24 h default grace.
    assert_eq!(
        authorize_retry(&paid, "key-1", Some(expires_ms + 23 * 3600 * 1000), None),
        RetryAuthorization::Ok
    );
    // 25 h after expiry: past the grace.
    assert_eq!(
        authorize_retry(&paid, "key-1", Some(expires_ms + 25 * 3600 * 1000), None),
        RetryAuthorization::Expired
    );
}

#[test]
fn refuses_a_retry_when_the_expiry_is_malformed() {
    let broken = Challenge {
        paid: true,
        expires_at: "not-a-date".to_string(),
        ..challenge("nonce-0004")
    };
    assert_eq!(
        authorize_retry(&broken, "key-1", Some(NOW), None),
        RetryAuthorization::Expired
    );
}
