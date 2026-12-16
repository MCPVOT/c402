//! Machine-readable discovery and payment status: what an autonomous agent
//! needs before it can decide to pay.

use crate::clock::{now_ms, parse_rfc3339_ms};
use crate::types::Challenge;
use serde::{Deserialize, Serialize};

/// Wire protocol version. Only changes when the wire format changes.
pub const C402_PROTOCOL_VERSION: &str = "2.2";
/// Where the discovery document is served.
pub const DISCOVERY_PATH: &str = "/.well-known/c402.json";
/// Rails a deployment may advertise.
pub const RAILS: &[&str] = &["wompi", "pse", "nequi", "daviplata", "bancolombia_transfer"];

/// `GET /.well-known/c402.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryDocument {
    pub protocol: String,
    pub version: String,
    pub currency: String,
    pub challenge: DiscoveryChallenge,
    pub settlement: DiscoverySettlement,
    pub receipt: DiscoveryReceipt,
    pub rails: Vec<String>,
    pub endpoints: DiscoveryEndpoints,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryChallenge {
    pub header: String,
    pub ttl_seconds: i64,
    pub redemption_grace_seconds: i64,
    pub max_outstanding_per_key: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverySettlement {
    pub settleable_statuses: Vec<String>,
    pub grace_seconds: i64,
    pub claim: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryReceipt {
    pub supported: bool,
    pub algorithm: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryEndpoints {
    pub status: String,
    pub discovery: String,
}

/// Options for [`build_discovery_document`].
#[derive(Debug, Clone, Default)]
pub struct DiscoveryOptions {
    pub currency: Option<String>,
    pub ttl_seconds: Option<i64>,
    pub redemption_grace_seconds: Option<i64>,
    pub settlement_grace_seconds: Option<i64>,
    pub max_outstanding_per_key: Option<usize>,
    pub rails: Option<Vec<String>>,
    pub receipt_supported: bool,
    pub receipt_version: Option<String>,
    pub status_endpoint: Option<String>,
}

/// Build the discovery document for a deployment.
pub fn build_discovery_document(opts: &DiscoveryOptions) -> DiscoveryDocument {
    DiscoveryDocument {
        protocol: "c402".to_string(),
        version: C402_PROTOCOL_VERSION.to_string(),
        currency: opts.currency.clone().unwrap_or_else(|| "COP".to_string()),
        challenge: DiscoveryChallenge {
            header: crate::http::Headers::CHALLENGE.to_string(),
            ttl_seconds: opts.ttl_seconds.unwrap_or(1800),
            redemption_grace_seconds: opts.redemption_grace_seconds.unwrap_or(86_400),
            max_outstanding_per_key: opts.max_outstanding_per_key.unwrap_or(20),
        },
        settlement: DiscoverySettlement {
            settleable_statuses: vec!["APPROVED".to_string(), "COMPLETED".to_string()],
            grace_seconds: opts.settlement_grace_seconds.unwrap_or(86_400),
            claim: "SET NX".to_string(),
        },
        receipt: DiscoveryReceipt {
            supported: opts.receipt_supported,
            algorithm: opts.receipt_supported.then(|| "HMAC-SHA256".to_string()),
            version: opts.receipt_supported.then(|| {
                opts.receipt_version
                    .clone()
                    .unwrap_or_else(|| crate::receipt::RECEIPT_VERSION.to_string())
            }),
        },
        rails: opts
            .rails
            .clone()
            .unwrap_or_else(|| RAILS.iter().map(|s| s.to_string()).collect()),
        endpoints: DiscoveryEndpoints {
            status: opts
                .status_endpoint
                .clone()
                .unwrap_or_else(|| "/c402/status/{nonce}".to_string()),
            discovery: DISCOVERY_PATH.to_string(),
        },
    }
}

/// Projected state of a payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentState {
    Unknown,
    Pending,
    Paid,
    Expired,
}

impl PaymentState {
    pub fn as_str(self) -> &'static str {
        match self {
            PaymentState::Unknown => "unknown",
            PaymentState::Pending => "pending",
            PaymentState::Paid => "paid",
            PaymentState::Expired => "expired",
        }
    }
}

/// Body of `GET /c402/status/<nonce>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentStatus {
    pub nonce: Option<String>,
    pub status: String,
    pub amount_cents: Option<i64>,
    pub currency: Option<String>,
    pub calls: Option<i64>,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    pub transaction_id: Option<String>,
}

/// Pure projection for a status endpoint.
///
/// A settled challenge reports `paid` even after expiry: the money moved.
/// An unpaid challenge past expiry reports `expired`. `unknown` covers both a
/// missing nonce and a store that could not answer - a status endpoint that
/// distinguished those would be a store-probing oracle.
pub fn describe_payment_status(
    challenge: Option<&Challenge>,
    now_ms_value: Option<i64>,
) -> PaymentStatus {
    let Some(challenge) = challenge else {
        return PaymentStatus {
            nonce: None,
            status: PaymentState::Unknown.as_str().to_string(),
            amount_cents: None,
            currency: None,
            calls: None,
            created_at: None,
            expires_at: None,
            transaction_id: None,
        };
    };

    let now = now_ms_value.unwrap_or_else(now_ms);
    let expired = parse_rfc3339_ms(&challenge.expires_at)
        .map(|ms| now > ms)
        .unwrap_or(false);
    let state = if challenge.paid {
        PaymentState::Paid
    } else if expired {
        PaymentState::Expired
    } else {
        PaymentState::Pending
    };

    PaymentStatus {
        nonce: Some(challenge.nonce.clone()),
        status: state.as_str().to_string(),
        amount_cents: Some(challenge.amount_cents),
        currency: Some(challenge.currency.clone()),
        calls: Some(challenge.calls),
        created_at: Some(challenge.created_at.clone()),
        expires_at: Some(challenge.expires_at.clone()),
        transaction_id: challenge.settled_transaction_id.clone(),
    }
}
