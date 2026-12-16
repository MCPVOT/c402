//! Published price ladder (COP). Keep in sync with SPEC.md.

use crate::money::cop_to_cents;

/// One rung of the ladder. `min_calls` is the inclusive lower bound of
/// requested extra calls; `price_cop` is in COP pesos; `calls` is what that
/// rung unlocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceTier {
    pub min_calls: i64,
    pub price_cop: i64,
    pub calls: i64,
}

/// Published c402 price ladder (COP).
pub const PRICE_TIERS: &[PriceTier] = &[
    PriceTier {
        min_calls: 1,
        price_cop: 25,
        calls: 50,
    },
    PriceTier {
        min_calls: 51,
        price_cop: 80,
        calls: 200,
    },
    PriceTier {
        min_calls: 201,
        price_cop: 300,
        calls: 1000,
    },
];

/// Minimum calls a 402 challenge may ask for, to avoid dust payments.
pub const MIN_CALLS_FOR_CHALLENGE: i64 = 50;

/// Resolved price.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Price {
    pub amount_cents: i64,
    pub calls: i64,
}

/// Errors from [`calculate_price`] / [`assert_price_ladder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PricingError {
    /// `extra_calls` was not a positive number.
    InvalidCalls,
    /// The ladder is empty, has a gap, or a rung is nonsense.
    InvalidLadder(String),
}

impl std::fmt::Display for PricingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PricingError::InvalidCalls => {
                write!(f, "calculate_price: extra_calls must be a positive number")
            }
            PricingError::InvalidLadder(why) => write!(f, "price ladder: {why}"),
        }
    }
}

impl std::error::Error for PricingError {}

/// Resolve the price for N additional calls.
///
/// The winner is the LAST rung whose `min_calls` the request reaches. Selection
/// is by `min_calls`, never by `calls`, so the table stays the single source of
/// truth: editing one column cannot make two selectors disagree.
pub fn calculate_price(extra_calls: i64) -> Result<Price, PricingError> {
    if extra_calls < 1 {
        return Err(PricingError::InvalidCalls);
    }
    let mut chosen = &PRICE_TIERS[0];
    for tier in PRICE_TIERS {
        if extra_calls >= tier.min_calls {
            chosen = tier;
        }
    }
    let amount_cents = cop_to_cents(chosen.price_cop as f64)
        .map_err(|why| PricingError::InvalidLadder(why.to_string()))?;
    Ok(Price {
        amount_cents,
        calls: chosen.calls,
    })
}

/// Validate a ladder: contiguous from 1, positive prices, `calls >= min_calls`.
pub fn assert_price_ladder(tiers: &[PriceTier]) -> Result<(), PricingError> {
    if tiers.is_empty() {
        return Err(PricingError::InvalidLadder(
            "price ladder is empty".to_string(),
        ));
    }
    let mut expected_min: i64 = 1;
    for tier in tiers {
        if tier.min_calls != expected_min {
            return Err(PricingError::InvalidLadder(format!(
                "price ladder gap: expected minCalls={expected_min}, got {}",
                tier.min_calls
            )));
        }
        if tier.price_cop <= 0 {
            return Err(PricingError::InvalidLadder(format!(
                "priceCop must be a positive integer at minCalls={}",
                tier.min_calls
            )));
        }
        if tier.calls < tier.min_calls {
            return Err(PricingError::InvalidLadder(format!(
                "calls must be >= minCalls at minCalls={}",
                tier.min_calls
            )));
        }
        expected_min = tier.calls + 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_ladder_is_valid() {
        assert!(assert_price_ladder(PRICE_TIERS).is_ok());
    }

    #[test]
    fn selects_by_min_calls() {
        assert_eq!(
            calculate_price(1),
            Ok(Price {
                amount_cents: 2500,
                calls: 50
            })
        );
        assert_eq!(
            calculate_price(50),
            Ok(Price {
                amount_cents: 2500,
                calls: 50
            })
        );
        assert_eq!(
            calculate_price(51),
            Ok(Price {
                amount_cents: 8000,
                calls: 200
            })
        );
        assert_eq!(
            calculate_price(201),
            Ok(Price {
                amount_cents: 30_000,
                calls: 1000
            })
        );
        assert_eq!(calculate_price(0), Err(PricingError::InvalidCalls));
        assert_eq!(calculate_price(-5), Err(PricingError::InvalidCalls));
    }

    #[test]
    fn rejects_gaps_and_nonsense_rungs() {
        let gapped = [
            PriceTier {
                min_calls: 1,
                price_cop: 25,
                calls: 50,
            },
            PriceTier {
                min_calls: 52,
                price_cop: 80,
                calls: 200,
            },
        ];
        assert!(assert_price_ladder(&gapped).is_err());

        let undercounted = [
            PriceTier {
                min_calls: 1,
                price_cop: 25,
                calls: 50,
            },
            PriceTier {
                min_calls: 51,
                price_cop: 80,
                calls: 40,
            },
        ];
        assert!(assert_price_ladder(&undercounted).is_err());

        let free = [PriceTier {
            min_calls: 1,
            price_cop: 0,
            calls: 50,
        }];
        assert!(assert_price_ladder(&free).is_err());
        assert!(assert_price_ladder(&[]).is_err());
    }
}
