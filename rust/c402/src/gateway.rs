//! Pure access decision, extracted so it is testable without any web framework.
//!
//! c402 requires FAIL CLOSED: when the challenge store is unreachable and the
//! caller has no prepaid credits, the request is refused (503) rather than
//! served for free. Serving it would let a store outage become free traffic.

/// What the gateway should do with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessDecision {
    /// Serve the request, then deduct one credit.
    Allow { remaining_credits: i64 },
    /// Answer 402 with a challenge.
    Pay,
    /// Answer 503 with Retry-After.
    Unavailable,
}

impl AccessDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            AccessDecision::Allow { .. } => "allow",
            AccessDecision::Pay => "pay",
            AccessDecision::Unavailable => "unavailable",
        }
    }
}

/// Decide access from the caller's balance and store health.
pub fn decide_access(
    credits_remaining: i64,
    store_available: bool,
    fail_closed: bool,
) -> AccessDecision {
    if credits_remaining > 0 {
        return AccessDecision::Allow {
            remaining_credits: credits_remaining,
        };
    }
    if !store_available && fail_closed {
        return AccessDecision::Unavailable;
    }
    AccessDecision::Pay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fails_closed_during_an_outage() {
        assert_eq!(decide_access(0, false, true), AccessDecision::Unavailable);
        assert_eq!(decide_access(0, true, true), AccessDecision::Pay);
        assert_eq!(decide_access(0, false, false), AccessDecision::Pay);
        assert_eq!(
            decide_access(3, false, true),
            AccessDecision::Allow {
                remaining_credits: 3
            }
        );
    }
}
