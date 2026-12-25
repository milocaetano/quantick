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
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};

use super::{CaptureSettings, LiquidityHistory, LiquidityRun, PRESENCE_INTENSITY};
use crate::heat_profile::BandRanks;
use crate::in_force::InForce;

/// Sizes are compared in sixteenths of an octave (about 4%): a size is
/// `2^(index / 16)`. Snapping there keeps a cut still while the book breathes.
fn sixteenths(size: f64) -> Option<f64> {
    (size.is_finite() && size > 0.0).then(|| 16.0 * size.log2())
}

/// The book's own distribution of resting sizes, cut into the ramp's bands:
/// a level is coloured by where it ranks among the book's levels, so each
/// stretch of the ramp holds its share of the book (the asset's heat
/// profile's [`BandRanks`]) whatever the instrument's sizes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatScale {
    /// The largest size of each band from 1 to 15, in sixteenths of an
    /// octave: the sample's quantile at that band's [`BandRanks`] share.
    pub cuts: [i32; 15],
    /// The size from which a level is a wall and reads at the top band
    /// whatever its rank or its band's width, in sixteenths of an octave:
    /// [`WALL_SPREADS`] spreads above the median, which the book's own
    /// largest levels may already pass.
    pub wall: i32,
    /// The shares the cuts were taken at, which a size is ranked against.
    pub ranks: BandRanks,
}

/// How far above the median a wall begins, in spreads: a spread is the log
/// distance from the median to the 90th percentile, so this is about 3.5
/// deviations of a log-normal book, a size two levels in ten thousand hold.
/// Rank alone cannot tell such a level from the top of the book's body:
/// both are simply the largest.
const WALL_SPREADS: f64 = 2.73;

/// The least spread, in sixteenths of an octave: in a book of near-equal
/// sizes a wall still begins about 1.6 times the usual level.
const MIN_SPREAD: f64 = 4.0;

/// The pinned scale's span under its maximum, in sixteenths of an octave:
/// a sixty-fourth of the maximum is its quiet end.
const PINNED_SPAN: f64 = 96.0;

/// Price levels a side, nearest the touch, the scale is measured on. A deep
/// book (BTC: 1,850 levels a side) is mostly far dust and far round-number
/// walls; measured whole, the dust would be most of the distribution. A book
/// no deeper than this is measured whole.
pub(crate) const NEAR_LEVELS: usize = 200;

/// How far back a measurement remembers the book, so one update cannot move it.
pub(crate) const SCALE_WINDOW_MS: i64 = 60_000;

/// How often, in book time, the scale is measured again.
pub(crate) const SCALE_STEP_MS: i64 = 15_000;

/// The least a cut or the wall must move, in sixteenths of an octave (about
/// 14%), for the scale in force to change: under it the book is only
/// breathing.
pub(crate) const SCALE_HYSTERESIS: i32 = 3;

impl HeatScale {
    /// The scale of the book `history` held over the last [`SCALE_WINDOW_MS`]:
    /// every size the price levels nearest the touch rested at in that
    /// window. A level that comes and goes between updates (a shallow MT5
    /// book's top wall) stays in the sample, so the cuts hold still while
    /// the book breathes. Without a book timestamp, the open runs alone.
    /// `None` when nothing holds a positive size. The trader's pinned maximum
    /// is not read here: [`LiquidityHistory::heat_scale_at`] applies it.
    #[must_use]
    pub fn measure<C: CaptureSettings>(history: &LiquidityHistory<C>) -> Option<Self> {
        let profile = history.capture.heat_profile;
        let once = profile.once_per_level;
        let sample = match history.latest_book_ms() {
            Some(latest) => near_touch(once, || {
                history.runs_intersecting(
                    latest.saturating_sub(SCALE_WINDOW_MS),
                    latest.saturating_add(1),
                )
            }),
            None => near_touch(once, || history.open_runs()),
        };
        Self::from_sample(sample, profile.band_ranks)
    }

    /// The distribution of `sample` (positive sizes per base price level),
    /// cut at `ranks`.
    #[must_use]
    pub fn from_sample(mut sample: Vec<Decimal>, ranks: BandRanks) -> Option<Self> {
        sample.retain(|quantity| *quantity > Decimal::ZERO);
        if sample.is_empty() {
            return None;
        }
        sample.sort_unstable();
        let at = |rank: f64| -> Option<f64> {
            let index = ((rank * sample.len() as f64).ceil() as usize).clamp(1, sample.len());
            sixteenths(sample[index - 1].to_f64()?)
        };
        let mut cuts = [0; 15];
        for (cut, rank) in cuts.iter_mut().zip(ranks.shares()) {
            *cut = at(rank)?.round() as i32;
        }
        let median = at(0.5)?;
        let spread = (at(0.9)? - median).max(MIN_SPREAD);
        let wall = (median + WALL_SPREADS * spread).round() as i32;
        Some(Self { cuts, wall, ranks })
    }

    /// The size the top cut stands for: the book's own near-the-top level at
    /// that time, the depletion floors' reference. Unlike the visible slice's
    /// 99th percentile it does not move with pan or zoom.
    #[must_use]
    pub fn top_size(&self) -> Option<Decimal> {
        Decimal::from_f64(2f64.powf(f64::from(self.cuts[14]) / 16.0))
    }

    /// The scale the trader pinned: full at `maximum`, the bands spaced on
    /// the log range down to a sixty-fourth of it and bent by the look's
    /// `gamma`, as the ramp position `position^gamma` cuts them; a size is
    /// still ranked against `ranks`.
    #[must_use]
    pub fn pinned(maximum: Decimal, gamma: f32, ranks: BandRanks) -> Option<Self> {
        let full = sixteenths(maximum.to_f64()?)?;
        let mut cuts = [0; 15];
        for (band, cut) in cuts.iter_mut().enumerate() {
            let position = ((band as f64 + 1.5) / 16.0).powf(1.0 / f64::from(gamma));
            *cut = (full - PINNED_SPAN * (1.0 - position)).ceil() as i32;
        }
        Some(Self {
            cuts,
            wall: cuts[14],
            ranks,
        })
    }

    /// The ramp band, 1 to 16, of a display band whose largest capture level
    /// holds `peak`: that level's rank among the book's levels, as it reads
    /// alone. A band grouping many levels is the warmest of them, never a
    /// function of how many it groups: display grouping follows the zoom, so
    /// a level read by its band's width would change colour with the zoom.
    /// A wall reads the top.
    #[must_use]
    pub fn band(&self, peak: f64) -> u32 {
        self.row_band(peak, 1)
    }

    /// The ramp band of a display row of `levels` capture levels whose
    /// largest holds `peak`, ranked among rows of as many levels: the chance
    /// that `levels` levels of the book all rank at or under that level,
    /// its rank to the power `levels`. One level reads as
    /// [`Self::band`]; a wall still reads the top.
    #[must_use]
    pub fn row_band(&self, peak: f64, levels: u32) -> u32 {
        let Some(size) = sixteenths(peak) else {
            return 1;
        };
        let size = size.round() as i32;
        if size >= self.wall {
            return 16;
        }
        let exponent = i32::try_from(levels.max(1)).unwrap_or(i32::MAX);
        let rank = self.rank(size).powi(exponent);
        1 + self.ranks.shares().filter(|cut| *cut < rank).count() as u32
    }

    /// The share of the book's levels at or under `size`. A size several
    /// cuts share takes the middle of their ranks, and a size between two
    /// cut sizes reads between their middles, so a larger size never ranks
    /// lower. Only sizes under the wall are ranked.
    fn rank(&self, size: i32) -> f64 {
        let rank_of = |count: usize| {
            count
                .checked_sub(1)
                .map_or(0.0, |index| self.ranks.share(index))
        };
        // One cut at a size is that size's rank; several are a tie.
        let middle = |from: usize, to: usize| {
            if to == from + 1 {
                rank_of(to)
            } else {
                (rank_of(from) + rank_of(to)) / 2.0
            }
        };
        let under = self.cuts.partition_point(|cut| *cut < size);
        let within = self.cuts.partition_point(|cut| *cut <= size);
        if within > under {
            return middle(under, within);
        }
        let Some(low) = under.checked_sub(1).map(|index| self.cuts[index]) else {
            return self.ranks.share(0) / 2.0;
        };
        let low_rank = middle(self.cuts.partition_point(|cut| *cut < low), under);
        let (high, high_rank) = self.cuts.get(under).map_or((self.wall, 1.0), |high| {
            let shared = self.cuts.partition_point(|cut| cut <= high);
            (*high, middle(under, shared))
        });
        let share = f64::from(size - low) / f64::from((high - low).max(1));
        low_rank + (high_rank - low_rank) * share
    }

    /// The ramp position of that band ([`Self::band`]): its band of the
    /// ramp's sixteen, never under the presence band.
    #[must_use]
    pub fn intensity(&self, peak: f64) -> f32 {
        self.row_intensity(peak, 1)
    }

    /// The ramp position of a row's band ([`Self::row_band`]).
    #[must_use]
    pub fn row_intensity(&self, peak: f64, levels: u32) -> f32 {
        (self.row_band(peak, levels) as f32 * PRESENCE_INTENSITY).max(PRESENCE_INTENSITY)
    }
}

/// Every positive size the runs `read` yields held on the [`NEAR_LEVELS`]
/// prices a side nearest the touch (the highest bids and the lowest asks):
/// each run's, or with `once_per_level` each price and size once. Read
/// twice, first for those prices, so the sample is allocated once: it is
/// measured on the book's own path.
fn near_touch<'a, I>(once_per_level: bool, read: impl Fn() -> I) -> Vec<Decimal>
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
    let lowest_bid = bids
        .iter()
        .rev()
        .nth(NEAR_LEVELS - 1)
        .or_else(|| bids.first())
        .copied();
    let highest_ask = asks
        .iter()
        .nth(NEAR_LEVELS - 1)
        .or_else(|| asks.last())
        .copied();
    let near = resting().filter(|run| match run.side {
        BookSide::Bid => lowest_bid.is_some_and(|lowest| run.price_bucket >= lowest),
        BookSide::Ask => highest_ask.is_some_and(|highest| run.price_bucket <= highest),
    });
    if once_per_level {
        let mut levels = Vec::with_capacity(held);
        levels.extend(near.map(|run| (run.side == BookSide::Ask, run.price_bucket, run.quantity)));
        levels.sort_unstable();
        levels.dedup();
        return levels.into_iter().map(|(_, _, size)| size).collect();
    }
    let mut sample = Vec::with_capacity(held);
    sample.extend(near.map(|run| run.quantity));
    sample
}

/// The scale in force over time: a step function of book time, extended
/// only at its newest end, so the scale of a past instant never changes.
#[derive(Debug, Clone, Default)]
pub(super) struct HeatScaleLog {
    /// Each scale and the instant it came into force, oldest first.
    steps: InForce<(i64, HeatScale)>,
    /// When the book was last measured.
    measured_ms: Option<i64>,
    /// Bumped whenever a step is added or dropped, so a reader that
    /// coloured bands on these steps knows whether it may keep them.
    revision: u64,
    /// How often every step was dropped: past instants then read another
    /// scale, which a step added at the newest end never does.
    restarts: u64,
}

impl HeatScaleLog {
    /// Whether a measurement is due at `now_ms`: none was taken yet, or the
    /// last is [`SCALE_STEP_MS`] old.
    pub(super) fn due(&self, now_ms: i64) -> bool {
        self.measured_ms
            .is_none_or(|measured| now_ms.saturating_sub(measured) >= SCALE_STEP_MS)
    }

    /// Put `measured` in force from `now_ms` when a cut or the wall left the
    /// scale in force by [`SCALE_HYSTERESIS`].
    pub(super) fn record(&mut self, now_ms: i64, measured: HeatScale) {
        self.measured_ms = Some(now_ms);
        let added = self.steps.observe((now_ms, measured), |(_, held)| {
            (measured.wall - held.wall).abs() >= SCALE_HYSTERESIS
                || measured
                    .cuts
                    .iter()
                    .zip(held.cuts)
                    .any(|(cut, held)| (cut - held).abs() >= SCALE_HYSTERESIS)
        });
        self.revision += u64::from(added);
    }

    /// The scale in force at `time_ms`; before the first one, the first.
    pub(super) fn at(&self, time_ms: i64) -> Option<HeatScale> {
        self.steps.at_or_first(time_ms).map(|step| step.1)
    }

    /// Changes whenever [`Self::at`] may answer differently for some instant.
    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    /// Changes whenever a past instant may read another scale.
    pub(super) fn restarts(&self) -> u64 {
        self.restarts
    }

    /// Drop the steps no instant at or after `cutoff_ms` reads.
    pub(super) fn prune(&mut self, cutoff_ms: i64) {
        let held = self.steps.len();
        self.steps.prune(cutoff_ms);
        self.revision += u64::from(self.steps.len() != held);
    }

    pub(super) fn clear(&mut self) {
        *self = Self {
            revision: self.revision + 1,
            restarts: self.restarts + 1,
            ..Self::default()
        };
    }
}

#[cfg(test)]
#[path = "heat_scale_tests.rs"]
pub(crate) mod tests;
