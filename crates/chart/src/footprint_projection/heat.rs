//! Percentile cuts for visible footprint display rows.
pub use quantick_appearance::heat::HEAT_STEP_COUNT;
use quantick_engine::FootprintLevel;
use rust_decimal::{Decimal, prelude::ToPrimitive as _};
use std::collections::BTreeMap;

/// Percentile cuts of the heat ramp over the visible ladders. Ranks, not ratios:
/// per-cell volume is skewed and regime-dependent, so a fixed denominator floors
/// quiet stretches and saturates busy ones; fixed percentiles keep the busiest cells
/// on top and the quiet ones on the floor. Uneven on purpose, spending bright steps
/// on the tail. Visible ladders, not the newest N: the scale describes what is seen.
const HEAT_PERCENTILES: [usize; 5] = [45, 68, 83, 93, 98];

/// One step's lower bound in quantity, ascending.  when there is
/// nothing on screen to measure — a ramp with an invented scale is a colour
/// key that means whatever it likes.
pub type HeatScale = [f64; 5];

pub fn heat_scale<'a>(
    rows: impl Iterator<Item = &'a BTreeMap<i64, FootprintLevel>>,
) -> Option<HeatScale> {
    let mut sides: Vec<f64> = rows
        .flat_map(BTreeMap::values)
        .flat_map(|level| {
            [
                level.buy.to_f64().unwrap_or(0.0),
                level.sell.to_f64().unwrap_or(0.0),
            ]
        })
        .filter(|volume| *volume > 0.0)
        .collect();
    // Display rows, not capture buckets: a drawn cell sums `k` buckets, so cutting the
    // raw grid lands at a different place in the distribution at every zoom and tick.
    if sides.is_empty() {
        return None;
    }
    sides.sort_by(f64::total_cmp);
    let last = sides.len() - 1;
    Some(HEAT_PERCENTILES.map(|pct| sides[last * pct / 100]))
}

/// Which heat step a quantity falls in. `reference` absent (no closed bars
/// yet) puts everything on the floor rather than inventing a scale.
pub fn heat_step(qty: Decimal, scale: Option<HeatScale>) -> usize {
    let Some(scale) = scale else { return 0 };
    let value = qty.to_f64().unwrap_or(0.0);
    // One past the last boundary it clears: below every cut is the floor.
    scale.iter().filter(|cut| value >= **cut).count()
}

#[cfg(test)]
#[path = "heat_tests.rs"]
mod heat_tests;
