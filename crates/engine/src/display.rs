//! Display spelling: painted values show at most [`DISPLAY_DECIMALS`] places, zeros stripped; tiny
//! non-zero values keep [`SMALL_SIGNIFICANT_DIGITS`] digits, never `0`. Stored values stay exact.

use rust_decimal::Decimal;

/// Most decimal places a painted number shows.
pub const DISPLAY_DECIMALS: u32 = 2;

/// Significant digits kept by a non-zero value below one display step.
pub const SMALL_SIGNIFICANT_DIGITS: u32 = 2;

/// Most decimal places a sub-step float is searched to before it counts
/// as zero.
const F64_MAX_DECIMALS: usize = 12;

/// `value` as displayed: rounded to [`DISPLAY_DECIMALS`] places, or to
/// [`SMALL_SIGNIFICANT_DIGITS`] significant digits when that rounding
/// would erase a non-zero value.
pub fn round_for_display(value: Decimal) -> Decimal {
    let mut places = DISPLAY_DECIMALS;
    let mut rounded = value.round_dp(places);
    if rounded.is_zero() && !value.is_zero() {
        while value.round_dp(places).is_zero() && places < value.scale() {
            places += 1;
        }
        rounded = value.round_dp(places + SMALL_SIGNIFICANT_DIGITS - 1);
    }
    rounded.normalize()
}

/// A decimal for display: at most two places, trailing zeros stripped.
pub fn display_decimal(value: Decimal) -> String {
    let rounded = round_for_display(value);
    if rounded.is_zero() {
        return "0".to_owned();
    }
    rounded.to_string()
}

/// A float for display, by the same rule as [`display_decimal`];
/// non-finite values keep their own spelling.
pub fn display_f64(value: f64) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let mut places = DISPLAY_DECIMALS as usize;
    let mut text = fixed(value, places);
    if text == "0" && value != 0.0 {
        while fixed(value, places) == "0" && places < F64_MAX_DECIMALS {
            places += 1;
        }
        if places < F64_MAX_DECIMALS {
            text = fixed(value, places + SMALL_SIGNIFICANT_DIGITS as usize - 1);
        }
    }
    text
}

/// `value` with `places` decimals, trailing zeros and a signed zero dropped.
fn fixed(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text.as_str()
    };
    match text {
        "-0" => "0".to_owned(),
        other => other.to_owned(),
    }
}

/// [`display_f64`] with an explicit `+` on gains, for a signed move.
pub fn display_signed_f64(value: f64) -> String {
    let text = display_f64(value);
    if value > 0.0 && text != "0" {
        format!("+{text}")
    } else {
        text
    }
}

#[cfg(test)]
#[path = "display_tests.rs"]
mod display_tests;
