//! Money helpers. c402 uses integer minor units (centavos) for COP.
//! COP has 2 decimal places, so 1 peso = 100 centavos.

/// COP has two decimal places.
pub const MINOR_UNITS_PER_MAJOR: i64 = 100;

/// COP pesos -> minor units (centavos). Accepts decimals, returns an integer.
///
/// Rejects non-finite and out-of-range input instead of saturating.
pub fn cop_to_cents(pesos: f64) -> Result<i64, &'static str> {
    if !pesos.is_finite() {
        return Err("cop_to_cents: amount must be a finite number");
    }
    let cents = (pesos * MINOR_UNITS_PER_MAJOR as f64).round();
    if cents < 0.0 || cents > i64::MAX as f64 {
        return Err("cop_to_cents: amount out of range");
    }
    Ok(cents as i64)
}

/// Minor units (centavos) -> COP pesos (may be fractional).
pub fn cents_to_cop(cents: i64) -> f64 {
    cents as f64 / MINOR_UNITS_PER_MAJOR as f64
}

/// True when the value is a valid positive integer minor-unit amount.
pub fn is_valid_amount_cents(value: i64) -> bool {
    value > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_and_rejects_bad_input() {
        assert_eq!(cop_to_cents(2500.0), Ok(250_000));
        assert_eq!(cop_to_cents(24.99), Ok(2499));
        assert_eq!(cents_to_cop(250_000), 2500.0);
        assert!(cop_to_cents(f64::NAN).is_err());
        assert!(cop_to_cents(f64::INFINITY).is_err());
        assert!(!is_valid_amount_cents(0));
        assert!(!is_valid_amount_cents(-1));
        assert!(is_valid_amount_cents(1));
    }
}
