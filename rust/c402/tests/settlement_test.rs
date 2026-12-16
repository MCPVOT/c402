mod common;

use c402::settlement::{verify_settlement, VerifyOptions, VerifyResult};
use c402::types::{Challenge, SettleReason};
use common::{challenge, event, iso_from_now};

fn opts_now(now_ms: i64) -> VerifyOptions {
    VerifyOptions {
        now_ms: Some(now_ms),
        ..Default::default()
    }
}

#[test]
fn accepts_an_approved_event_matching_amount_and_currency() {
    let result = verify_settlement(
        &challenge("nonce-0001"),
        &event("nonce-0001"),
        &VerifyOptions::default(),
    );
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn rejects_a_status_that_does_not_mean_money_moved() {
    for status in ["DECLINED", "VOIDED", "ERROR", "PENDING", "approved", ""] {
        let mut e = event("nonce-0001");
        e.status = status.to_string();
        assert_eq!(
            verify_settlement(&challenge("nonce-0001"), &e, &VerifyOptions::default()),
            VerifyResult::Refused(SettleReason::InvalidStatus),
            "status {status:?} must not settle"
        );
    }
    let mut completed = event("nonce-0001");
    completed.status = "COMPLETED".to_string();
    assert!(verify_settlement(
        &challenge("nonce-0001"),
        &completed,
        &VerifyOptions::default()
    )
    .is_ok());
}

#[test]
fn amount_must_match_exactly_in_centavos() {
    let mut under = event("nonce-0001");
    under.amount_in_cents = 2_499;
    assert_eq!(
        verify_settlement(&challenge("nonce-0001"), &under, &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::AmountMismatch)
    );

    // 2500 "pesos" (250_000 cents) sent as 2500 cents is the classic unit bug.
    let mut unit_bug = event("nonce-0001");
    unit_bug.amount_in_cents = 2500;
    let c = Challenge {
        amount_cents: 250_000,
        ..challenge("nonce-0001")
    };
    assert_eq!(
        verify_settlement(&c, &unit_bug, &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::AmountMismatch)
    );

    let mut over = event("nonce-0001");
    over.amount_in_cents = 2_501;
    assert_eq!(
        verify_settlement(&challenge("nonce-0001"), &over, &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::AmountMismatch)
    );
}

#[test]
fn currency_must_match_case_insensitively_but_exactly() {
    let mut usd = event("nonce-0001");
    usd.currency = "USD".to_string();
    assert_eq!(
        verify_settlement(&challenge("nonce-0001"), &usd, &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::CurrencyMismatch)
    );
    let mut empty = event("nonce-0001");
    empty.currency = String::new();
    assert_eq!(
        verify_settlement(&challenge("nonce-0001"), &empty, &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::CurrencyMismatch)
    );
    let mut lower = event("nonce-0001");
    lower.currency = "cop".to_string();
    assert!(verify_settlement(&challenge("nonce-0001"), &lower, &VerifyOptions::default()).is_ok());
}

#[test]
fn accepts_settlement_inside_the_grace_and_rejects_beyond_it() {
    let expires_ms = chrono::DateTime::parse_from_rfc3339(&iso_from_now(0))
        .unwrap()
        .timestamp_millis();
    let c = Challenge {
        expires_at: iso_from_now(0),
        ..challenge("nonce-0001")
    };
    let e = event("nonce-0001");
    // exactly at the grace edge is still accepted
    assert!(verify_settlement(&c, &e, &opts_now(expires_ms + 86_400 * 1000)).is_ok());
    // one millisecond past it is refused
    assert_eq!(
        verify_settlement(&c, &e, &opts_now(expires_ms + 86_400 * 1000 + 1)),
        VerifyResult::Refused(SettleReason::ExpiredBeyondGrace)
    );
}

#[test]
fn refuses_a_challenge_with_a_malformed_expiry_instead_of_failing_open() {
    let c = Challenge {
        expires_at: "garbage".to_string(),
        ..challenge("nonce-0001")
    };
    assert_eq!(
        verify_settlement(&c, &event("nonce-0001"), &VerifyOptions::default()),
        VerifyResult::Refused(SettleReason::InvalidChallenge)
    );
}
