//! The only transcendental call site in the crate.
//!
//! `f64::powf`, `exp`, `ln`, `log10` defer to the platform libm and round
//! differently across platforms, breaking bit-exact determinism, so every
//! transcendental goes through this module and the pure-Rust `libm` crate.
//! `tests/fmath_guard.rs` fails the build on std calls elsewhere in `src/`.

/// `base` raised to `exponent` (`math.pow`).
#[must_use]
pub fn pow(base: f64, exponent: f64) -> f64 {
    libm::pow(base, exponent)
}

/// `e^x` (`math.exp`).
#[must_use]
pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}

/// Natural logarithm (`math.log`).
#[must_use]
pub fn ln(x: f64) -> f64 {
    libm::log(x)
}

/// Base-10 logarithm (`math.log10`).
#[must_use]
pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}

#[cfg(test)]
#[path = "fmath_tests.rs"]
mod fmath_tests;
