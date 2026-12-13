//! Price gridlines spaced by room on screen rather than by a fixed count.
//!
//! The step is the smallest round one whose lines stand at least a given
//! number of pixels apart, from 1, 2, 2.5, 4 and 5 times a power of ten, so a
//! tall chart gets more lines rather than taller cells.

/// Multipliers of a power of ten a step may take, smallest first. Each is at
/// most twice the one before, so the spacing chosen stays under twice the floor.
const STEP_MANTISSAS: [f64; 5] = [1.0, 2.0, 2.5, 4.0, 5.0];

/// Most lines one call returns, whatever the inputs: a guard, not a policy.
const MAX_LINES: usize = 256;

/// The round price step whose lines stand at least `min_spacing_px` apart on
/// an axis `height_px` tall spanning `[lo, hi]`, or `None` for an empty or
/// degenerate axis.
#[must_use]
pub fn step(lo: f64, hi: f64, height_px: f32, min_spacing_px: f32) -> Option<f64> {
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0 && height_px.is_finite() && height_px > 0.0) {
        return None;
    }
    if !(min_spacing_px.is_finite() && min_spacing_px > 0.0) {
        return None;
    }
    let least = span * f64::from(min_spacing_px) / f64::from(height_px);
    let decade = 10_f64.powf(least.log10().floor());
    [decade, decade * 10.0]
        .into_iter()
        .flat_map(|power| STEP_MANTISSAS.map(|mantissa| mantissa * power))
        .find(|candidate| *candidate >= least * (1.0 - 1e-9))
}

/// The prices of the lines: every multiple of [`step`] inside `[lo, hi]`.
/// Computed from the multiple's index, so no error accumulates up the axis.
#[must_use]
pub fn ticks(lo: f64, hi: f64, height_px: f32, min_spacing_px: f32) -> Vec<f64> {
    let Some(step) = step(lo, hi, height_px, min_spacing_px) else {
        return Vec::new();
    };
    let first = (lo / step).ceil();
    (0..MAX_LINES)
        .map(|index| (first + index as f64) * step)
        .take_while(|price| *price <= hi + step * 1e-9)
        .collect()
}

#[cfg(test)]
#[path = "price_grid_tests.rs"]
mod price_grid_tests;
