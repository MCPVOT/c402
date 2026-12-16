//! # c402 - HTTP 402 for Colombian fiat, in Rust
//!
//! This crate is the Rust counterpart of the TypeScript core in `src/`. It
//! implements the protocol rules that carry money:
//!
//! * challenge creation with a per-key outstanding cap that forgets expired challenges
//! * settlement verification (status, exact amount, currency, grace window) BEFORE any claim
//! * an atomic claim (`claim_once`) as the only double-grant gate, with `release_claim` on a failed grant
//! * a store outage is always [`SettleReason::StoreUnavailable`] - never `unknown_challenge`, never `claim_lost`
//! * Wompi checksum verification over the raw body (constant time), reference/nonce parsing
//! * `X-402-Challenge` payload encode/parse with version negotiation
//! * discovery document and payment-status projection
//! * `c402-receipt-v1` HMAC-SHA256 receipts, byte-identical to `src/receipt.ts` and `rust/c402-verify`
//!
//! ## What is different from the TypeScript core
//!
//! * The API is synchronous. A store is a trait ([`ChallengeStore`]) - implement it
//!   over Redis, Postgres or in-process memory. Errors from the trait mean "the store
//!   could not answer" (an outage), which is exactly how the protocol distinguishes a
//!   dropped payment from a lost race: `Err(_)` is a `503`, `Ok(false)` from
//!   [`ChallengeStore::claim_once`] is a lost race.
//! * No Upstash REST store and no web-framework adapters ship in this crate. The
//!   TypeScript repo has both (`src/stores/upstash-rest.ts`, `adapters/next/`); the
//!   Rust trait is the seam for your own.
//! * Money is `i64` minor units everywhere. Callers must not pass peso values.
//!
//! ## Protocol version
//!
//! Wire protocol `2.2`. Package version tracks code, not the wire format.

#![forbid(unsafe_code)]

pub mod challenge;
mod clock;
pub mod discovery;
pub mod gateway;
pub mod http;
pub mod ledger;
pub mod money;
pub mod pricing;
pub mod receipt;
pub mod settlement;
pub mod stores;
pub mod types;
pub mod wompi;

pub use challenge::{
    authorize_retry, create_challenge, settle_and_grant, ChallengeLimitError, CreateChallengeError,
    CreateChallengeOptions, RetryAuthorization,
};
pub use discovery::{
    build_discovery_document, describe_payment_status, DiscoveryDocument, DiscoveryOptions,
    PaymentState, PaymentStatus, C402_PROTOCOL_VERSION, DISCOVERY_PATH, RAILS,
};
pub use gateway::{decide_access, AccessDecision};
pub use http::{
    build_402_body, build_challenge_payload, encode_challenge_header, parse_challenge_header,
    ChallengePayload, ChallengePayloadOptions, Headers,
};
pub use ledger::StoreCreditLedger;
pub use money::{cents_to_cop, cop_to_cents, is_valid_amount_cents, MINOR_UNITS_PER_MAJOR};
pub use pricing::{
    assert_price_ladder, calculate_price, Price, PriceTier, PricingError, MIN_CALLS_FOR_CHALLENGE,
    PRICE_TIERS,
};
pub use receipt::{
    hash_api_key, normalize_receipt_text, parse_receipt_text, receipt_signing_input, sign_receipt,
    sign_receipt_payload, verify_receipt, verify_receipt_text, ParsedReceiptText, Receipt,
    ReceiptFailure, ReceiptPayload, RECEIPT_VERSION,
};
pub use settlement::{verify_settlement, VerifyOptions, VerifyResult, DEFAULT_SETTLEABLE_STATUSES};
pub use stores::MemoryStore;
pub use types::{
    C402Config, Challenge, ChallengePatch, ChallengeStore, CreditLedger, LedgerError, SettleReason,
    SettleResult, SettlementEvent, StoreError,
};
pub use wompi::{
    build_challenge_reference, build_checkout_url, compute_event_checksum, is_approved_status,
    parse_nonce_from_reference, parse_wompi_event, verify_event_checksum, CheckoutUrlOptions,
    SETTLEABLE_STATUSES,
};
