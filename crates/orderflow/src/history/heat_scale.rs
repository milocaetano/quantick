//! The scale heat bands are coloured against, and the record of how it
//! moved. It is measured on the book's levels nearest the touch at capture
//! resolution, never on the visible slice, the display grouping or the cell
//! cap, so wheel zoom and pan cannot recolour a level; and a band reads the
//! scale in force when it began ([`LiquidityHistory::heat_scale_at`]), so a
//! later book cannot recolour the past. Owned by the history: it measures
//! as the book arrives and is told the time by the book's own stamps.

use std::collections::BTreeSet;

use quantick_orderbook::BookSide;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::{IntensityMode, LiquidityHistory, LiquidityRun, PRESENCE_INTENSITY};

/// The scale's anchors in quarter-octave indices: a value is `2^(index / 4)`.
///
/// Snapping to quarter octaves (about 19%) keeps the anchors still while the
/// book breathes: one moves only when its percentile crosses a boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatScale {
    /// The quiet end: the 10th percentile, snapped down.
    pub floor_q: i32,
    /// The full end, snapped up: [`HEADROOM`] times the book's usual spread
    /// above its usual top, so only a size far outside the book reads full.
    pub full_q: i32,
}

/// Narrowest and widest span between the anchors, in quarter octaves.
const MIN_SPAN_Q: i32 = 8;
const MAX_SPAN_Q: i32 = 48;

/// How far above the book's usual top (its 90th percentile) the full end
/// sits, in multiples of the log distance from the median to that top. On a
/// log-normal book the full end is then about 4.5 deviations out: the body
/// of the book, and the largest level of a wide display band, stay in the
/// low half of the ramp, and only a wall reaches its top.
const HEADROOM: f64 = 2.5;

/// The least headroom, in quarter octaves: a book of near-equal sizes still
/// needs twice its usual top to read full.
const MIN_HEADROOM_Q: f64 = 4.0;

/// Price levels a side, nearest the touch, the scale is measured on. A deep
/// book (BTC: 1,850 levels a side) is mostly far dust and far round-number
/// walls; measured whole, the dust set the quiet anchor and every level a
/// trader reads climbed the ramp. A book no deeper than this is measured
/// whole.
pub(crate) const NEAR_LEVELS: usize = 200;

/// How far back a measurement remembers the book, so one update cannot move it.
pub(crate) const SCALE_WINDOW_MS: i64 = 60_000;

/// How often, in book time, the scale is measured again.
pub(crate) const SCALE_STEP_MS: i64 = 15_000;

/// The least an anchor must move, in quarter octaves, for the scale in
/// force to change: under it the book is only breathing.
const SCALE_HYSTERESIS_Q: i32 = 2;

impl HeatScale {
    /// The scale of the book `history` held over the last [`SCALE_WINDOW_MS`]:
    /// every size the price levels nearest the touch rested at in that
    /// window. A level that comes and goes between updates (a shallow MT5
    /// book's top wall) stays in the sample, so the anchors hold still while
    /// the book breathes. Without a book timestamp, the open runs alone.
    /// `None` when nothing holds a positive size. The trader's pinned maximum
    /// is not read here: [`LiquidityHistory::heat_scale_at`] applies it.
    #[must_use]
    pub fn measure(history: &LiquidityHistory) -> Option<Self> {
        let sample = match history.latest_book_ms() {
            Some(latest) => near_touch(|| {
                history.runs_intersecting(
                    latest.saturating_sub(SCALE_WINDOW_MS),
                    latest.saturating_add(1),
                )
            }),
            None => near_touch(|| history.open_runs()),
        };
        Self::from_sample(sample, &IntensityMode::VisibleP99)
    }

    /// The scale of `sample` (positive sizes per base price level) under `mode`.
    #[must_use]
    pub fn from_sample(mut sample: Vec<Decimal>, mode: &IntensityMode) -> Option<Self> {
        sample.retain(|quantity| *quantity > Decimal::ZERO);
        let (floor_q, full_q) = match mode {
            IntensityMode::Fixed(maximum) if *maximum > Decimal::ZERO => (
                quarter_octaves(*maximum / Decimal::from(64))?,
                quarter_octaves(*maximum)?,
            ),
            _ => {
                if sample.is_empty() {
                    return None;
                }
                sample.sort_unstable();
                let [quiet, typical, top] =
                    [10, 50, 90].map(|k| quarter_octaves(percentile(&sample, k)));
                let top = top?;
                let headroom = (HEADROOM * (top - typical?)).max(MIN_HEADROOM_Q);
                (quiet?, top + headroom)
            }
        };
        let full_q = (full_q - 1e-9).ceil() as i32;
        let floor_q = (floor_q + 1e-9).floor() as i32;
        let span_q = (full_q - floor_q).clamp(MIN_SPAN_Q, MAX_SPAN_Q);
        Some(Self {
            floor_q: full_q - span_q,
            full_q,
        })
    }

    /// The size per base price level that reads full.
    #[must_use]
    pub fn full(&self) -> f64 {
        2.0_f64.powf(f64::from(self.full_q) / 4.0)
    }

    /// The size per base price level at the quiet end.
    #[must_use]
    pub fn floor(&self) -> f64 {
        2.0_f64.powf(f64::from(self.floor_q) / 4.0)
    }

    /// Where `per_level` (resting size per base price level) sits between the
    /// anchors on a log scale, 0 at the floor and 1 at full: equal size
    /// ratios are equal steps, and at or above the full end is the top.
    #[must_use]
    pub fn position(&self, per_level: f64) -> f64 {
        if !(per_level.is_finite() && per_level > 0.0) {
            return 0.0;
        }
        let span = f64::from((self.full_q - self.floor_q).max(1));
        ((4.0 * per_level.log2() - f64::from(self.floor_q)) / span).clamp(0.0, 1.0)
    }

    /// The ramp position of `per_level` under the look's `gamma`: the
    /// position raised to it, never below the presence band, so any resting
    /// size is painted.
    #[must_use]
    pub fn intensity(&self, per_level: f64, gamma: f32) -> f32 {
        let curve = self.position(per_level).powf(f64::from(gamma)) as f32;
        curve.max(PRESENCE_INTENSITY)
    }
}

/// Every positive size the runs `read` yields held on the [`NEAR_LEVELS`]
/// prices a side nearest the touch: the highest bids and the lowest asks.
/// Read twice, first for those prices, so the sample is allocated once: it
/// is measured on the book's own path.
fn near_touch<'a, I>(read: impl Fn() -> I) -> Vec<Decimal>
where
    I: Iterator<Item = &'a LiquidityRun>,
{
    let resting = || read().filter(|run| run.quantity > Decimal::ZERO);
    let mut prices: [BTreeSet<Decimal>; 2] = Default::default();
    let mut held = 0;
    for run in resting() {
        prices[usize::from(run.side == BookSide::Ask)].insert(run.price_bucket);
        held += 1;
    }
    let [bids, asks] = prices;
    // The farthest price of each side still inside the near band.
    let lowest_bid = bids.iter().rev().take(NEAR_LEVELS).last().copied();
    let highest_ask = asks.iter().take(NEAR_LEVELS).last().copied();
    let mut sample = Vec::with_capacity(held);
    sample.extend(
        resting()
            .filter(|run| match run.side {
                BookSide::Bid => lowest_bid.is_some_and(|lowest| run.price_bucket >= lowest),
                BookSide::Ask => highest_ask.is_some_and(|highest| run.price_bucket <= highest),
            })
            .map(|run| run.quantity),
    );
    sample
}

/// `p(k)` over an ascending, non-empty `sorted`: the element at
/// `max(1, ceil(k * n / 100)) - 1`.
fn percentile(sorted: &[Decimal], k: usize) -> Decimal {
    let rank = (k * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

/// `quantity` in quarter octaves, unsnapped.
fn quarter_octaves(quantity: Decimal) -> Option<f64> {
    Some(4.0 * quantity.to_f64()?.log2())
}

/// The scale in force over time: a step function of book time, extended
/// only at its newest end, so the scale of a past instant never changes.
#[derive(Debug, Clone, Default)]
pub(super) struct HeatScaleLog {
    /// Each scale and the instant it came into force, oldest first.
    steps: Vec<(i64, HeatScale)>,
    /// When the book was last measured.
    measured_ms: Option<i64>,
}

impl HeatScaleLog {
    /// Whether a measurement is due at `now_ms`: none was taken yet, or the
    /// last is [`SCALE_STEP_MS`] old.
    pub(super) fn due(&self, now_ms: i64) -> bool {
        self.measured_ms
            .is_none_or(|measured| now_ms.saturating_sub(measured) >= SCALE_STEP_MS)
    }

    /// Put `measured` in force from `now_ms` when it left the scale in force
    /// by [`SCALE_HYSTERESIS_Q`] on either anchor.
    pub(super) fn record(&mut self, now_ms: i64, measured: HeatScale) {
        self.measured_ms = Some(now_ms);
        let moved = self.steps.last().is_none_or(|(_, held)| {
            (measured.full_q - held.full_q).abs() >= SCALE_HYSTERESIS_Q
                || (measured.floor_q - held.floor_q).abs() >= SCALE_HYSTERESIS_Q
        });
        if moved {
            self.steps.push((now_ms, measured));
        }
    }

    /// The scale in force at `time_ms`; before the first one, the first.
    pub(super) fn at(&self, time_ms: i64) -> Option<HeatScale> {
        let after = self
            .steps
            .partition_point(|(from_ms, _)| *from_ms <= time_ms);
        self.steps.get(after.saturating_sub(1)).map(|step| step.1)
    }

    /// Drop the steps no instant at or after `cutoff_ms` reads.
    pub(super) fn prune(&mut self, cutoff_ms: i64) {
        let in_force = self
            .steps
            .partition_point(|(from_ms, _)| *from_ms <= cutoff_ms);
        self.steps.drain(..in_force.saturating_sub(1));
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
#[path = "heat_scale_tests.rs"]
pub(crate) mod tests;
