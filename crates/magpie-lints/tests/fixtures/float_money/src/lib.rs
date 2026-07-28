//! Fixture crate source for the `float_money` lint test: money math done
//! wrong, on purpose. This tree is NOT a workspace member and is never
//! compiled; the lint must fire on it.

/// Sums an account balance in floating-point dollars (the defect).
pub fn balance_dollars(amounts: &[f64]) -> f64 {
    amounts.iter().sum()
}

/// Converts to cents through an `f32` (also a defect).
pub fn to_cents(dollars: f32) -> i64 {
    (dollars * 100.0) as i64
}
