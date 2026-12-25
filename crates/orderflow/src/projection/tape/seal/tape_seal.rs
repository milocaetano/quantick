//! What the worker's next pass and a painter may keep of the native tape.
//!
//! The worker seals the cells before its newest window under a [`TapeKey`],
//! what they were folded under compared by value. Its next pass with an equal
//! key copies them and folds only later prints (`tape_reuse.rs`); a later
//! publication of the same [`TapeLineage`] carries them unchanged, so the
//! painter reconciles only what follows the seal. The seal is proven, not
//! assumed: any difference below the previous seal starts a new lineage.
//! Unpublished accepted prints travel beside the frame as a [`TapeOverlay`].

use std::sync::{Arc, OnceLock};

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use crate::config::theme::OrderflowRenderStyle;
use crate::interaction::AggressionCluster;
use crate::projection::dots::{native_grouping, window_start};
use crate::projection::{
    AggressionPrimitive, CellRun, HeatmapProjection, PriceWindow, TapeFacts, VolumeDots, pending,
};
use crate::rebuild_cause::TapeRefold;
use crate::timeline::BarTimeline;
use crate::{HeatmapConfig, LiquidityHistory};

/// One run of publications that agree on every sealed cell. Compared by
/// allocation, never by value: two runs are never the same run.
#[derive(Debug, Default, PartialEq)]
pub struct TapeLineage;

/// What native cells are folded under, compared by value: equal keys fold
/// the same prints into the same cells.
#[derive(Debug, Clone, PartialEq)]
pub struct TapeKey {
    /// The history's epoch ([`LiquidityHistory::epoch`]): no cell continues
    /// across a snapshot, a gap or a regroup.
    pub history: u64,
    /// The settings the fold reads ([`HeatmapConfig::tape_fold`]).
    pub fold: Arc<HeatmapConfig>,
    /// The native window the cells are keyed on.
    pub window_ms: i64,
    /// The native price bucket the cells are keyed on; auto-sized from the
    /// prints, so no setting names it.
    pub native_width: Decimal,
}

impl TapeKey {
    /// The key of cells folded now from `history` in `window_ms` windows.
    pub(crate) fn of(history: &LiquidityHistory, window_ms: i64) -> Self {
        let config = history.config();
        Self {
            history: history.epoch(),
            fold: Arc::new(config.tape_fold()),
            window_ms,
            native_width: native_grouping(config).bucket_width,
        }
    }

    /// What keeps cells folded now from `history` in `window_ms` windows
    /// from carrying this key; `None` when they would carry it. [`Self::of`]
    /// without building one.
    pub(crate) fn refold(&self, history: &LiquidityHistory, window_ms: i64) -> Option<TapeRefold> {
        let config = history.config();
        if self.history != history.epoch() {
            Some(TapeRefold::Coverage)
        } else if self.window_ms != window_ms {
            Some(TapeRefold::Window)
        } else if self.native_width != native_grouping(config).bucket_width {
            Some(TapeRefold::Bucket)
        } else if *self.fold != config.tape_fold() {
            Some(TapeRefold::FoldSettings)
        } else {
            None
        }
    }
}

/// The part of a published tape the worker's next pass and a painter may
/// keep from an earlier frame of the same lineage.
///
/// Equal when the sealed tapes are: the settings in the key
/// ([`TapeKey::fold`]) are the worker's bookkeeping for its next pass, so two
/// settings that fold the same cells seal equal tapes.
#[derive(Debug, Clone)]
pub struct TapeSeal {
    /// Frames sharing this allocation agree on every cell before
    /// [`through_ms`](Self::through_ms), eviction at the front aside.
    pub lineage: Arc<TapeLineage>,
    /// Native windows starting before this instant are sealed.
    pub through_ms: i64,
    /// What the cells were folded under.
    pub key: TapeKey,
    /// Where the tape the cells were folded for began.
    pub lane_from_ms: Option<i64>,
    /// Prints the worker's history had accepted when the cells were folded.
    pub recorded: u64,
}

impl PartialEq for TapeSeal {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            lineage,
            through_ms,
            key,
            lane_from_ms,
            recorded,
        } = self;
        *lineage == other.lineage
            && *through_ms == other.through_ms
            && key.window_ms == other.key.window_ms
            && key.native_width == other.key.native_width
            && *lane_from_ms == other.lane_from_ms
            && *recorded == other.recorded
    }
}

/// What the worker knew when it sealed a tape; fields mirror `TapeSeal`.
#[derive(Debug, Clone)]
pub(crate) struct SealInputs {
    pub(crate) key: TapeKey,
    /// Cells before this instant's window are sealed; `None` seals nothing.
    pub(crate) seal_from_ms: Option<i64>,
    pub(crate) lane_from_ms: Option<i64>,
    pub(crate) recorded: u64,
}

/// Stamp `next` with the seal a painter may trust.
///
/// Cells before the window of `seal_from_ms` are sealed. If one changes
/// anyway, the comparison with `previous` below its own seal starts a new
/// lineage.
pub(crate) fn seal_tape(next: &mut TapeFacts, previous: Option<&TapeFacts>, inputs: SealInputs) {
    let SealInputs {
        key,
        seal_from_ms,
        lane_from_ms,
        recorded,
    } = inputs;
    let Some(seal_from_ms) = seal_from_ms else {
        next.seal = None;
        return;
    };
    let window_ms = key.window_ms;
    let through_ms = window_start(seal_from_ms, window_ms);
    let lineage = previous
        .and_then(|previous| {
            let seal = previous.seal.as_ref()?;
            (seal.key == key
                && sealed_cells(previous, next.clusters.first(), seal.through_ms, window_ms)
                    == sealed_cells(next, next.clusters.first(), seal.through_ms, window_ms))
            .then(|| Arc::clone(&seal.lineage))
        })
        .unwrap_or_default();
    next.seal = Some(TapeSeal {
        lineage,
        through_ms,
        key,
        lane_from_ms,
        recorded,
    });
}

/// The cells of `facts` from the window of `front` (the newer frame's oldest
/// cell) up to `through_ms`.
fn sealed_cells<'a>(
    facts: &'a TapeFacts,
    front: Option<&AggressionCluster>,
    through_ms: i64,
    window_ms: i64,
) -> CellRun<'a> {
    let front = front
        .map_or(through_ms, |cell| {
            window_start(cell.first_timestamp_ms, window_ms)
        })
        .min(through_ms);
    facts
        .clusters
        .range(window_run(facts, front, through_ms, window_ms))
}

/// Where the cells of `facts` whose window starts in `from_ms..through_ms`
/// lie. Cells are ordered by their first execution, so the run is contiguous.
pub(in crate::projection) fn window_run(
    facts: &TapeFacts,
    from_ms: i64,
    through_ms: i64,
    window_ms: i64,
) -> std::ops::Range<usize> {
    let window = |cell: &AggressionCluster| window_start(cell.first_timestamp_ms, window_ms);
    let low = facts
        .clusters
        .partition_point(|cell| window(cell) < from_ms);
    let high = facts
        .clusters
        .partition_point(|cell| window(cell) < through_ms);
    low..high.max(low)
}

/// The accepted prints a published frame does not hold yet, as the native
/// cells they touch.
#[derive(Debug)]
pub struct TapeOverlay {
    /// The touched cells, folded with the published cell of the same key,
    /// which each supersedes; shared by the frames no new print changed.
    pub cells: Arc<[AggressionCluster]>,
    /// The pending lane's start: published cells before it are left out.
    pub from_ms: i64,
    /// The eviction horizon across the published frame and the suffix.
    pub evicted_through_ms: Option<i64>,
    /// The display floor a cell must reach to be drawn.
    pub floor: crate::config::DisplayFloor,
    /// Recorded opening windows across the published frame and the suffix.
    pub opening_bursts: Vec<i64>,
    pub(crate) complete: PendingInputs,
    projection: OnceLock<HeatmapProjection>,
}

/// Everything the complete pending projection is built from.
#[derive(Debug)]
pub(crate) struct PendingInputs {
    /// The pending prints, shared by every frame until one arrives or leaves.
    pub(crate) trades: Arc<[Trade]>,
    pub(crate) published: Arc<HeatmapProjection>,
    pub(crate) config: HeatmapConfig,
    pub(crate) timeline: BarTimeline,
    pub(crate) prices: PriceWindow,
    pub(crate) dots: VolumeDots,
    /// `(regions, published slots)` when the tape moves into the published
    /// frame's lane.
    pub(crate) lanes: Option<(usize, usize)>,
}

impl TapeOverlay {
    pub(crate) fn new(
        cells: Arc<[AggressionCluster]>,
        from_ms: i64,
        evicted_through_ms: Option<i64>,
        opening_bursts: Vec<i64>,
        complete: PendingInputs,
    ) -> Self {
        Self {
            cells,
            from_ms,
            evicted_through_ms,
            floor: complete.config.bubbles.display_floor(),
            opening_bursts,
            complete,
            projection: OnceLock::new(),
        }
    }

    /// The published frame with every pending print placed on it, built on
    /// first use.
    pub fn projection(&self) -> &HeatmapProjection {
        self.projection.get_or_init(|| {
            let inputs = &self.complete;
            let mut projection = pending::project_suffix(
                inputs.trades.iter(),
                self.evicted_through_ms,
                self.opening_bursts.clone(),
                Some(inputs.published.as_ref()),
                &inputs.config,
                &inputs.timeline,
                inputs.prices,
                &inputs.dots,
            );
            if let Some((regions, slots)) = inputs.lanes {
                into_lane_of(&mut projection, regions, slots);
            }
            projection
        })
    }
}

/// Move the live marks from the lane (last region) of a frame split into
/// `from` regions to that of one split into `to`, keeping their fraction of
/// it; the published candle marks already speak in `to` regions.
pub(crate) fn into_lane_of(projection: &mut HeatmapProjection, from: usize, to: usize) {
    let relabel = lane_relabel(from, to);
    for mark in projection.aggressions.iter_mut().filter(|mark| mark.live) {
        mark.x = relabel(mark.x);
    }
    projection.live_now_x = projection.live_now_x.map(relabel);
}

/// [`into_lane_of`]'s mapping of one normalized x.
pub(crate) fn lane_relabel(from: usize, to: usize) -> impl Fn(f64) -> f64 {
    let (from, to) = (from as f64, to as f64);
    move |x: f64| (to - 1.0 + (x * from - (from - 1.0))) / to
}

/// Whether the painter draws `mark` as a bubble: its pane's switch is on, it
/// does not claim a side the canvas hides, and its side is shown.
///
/// A two-sided mark is sized by both sides together, so with one side hidden
/// it is withheld rather than drawn at a size the canvas does not show.
#[must_use]
pub fn draws_bubble(style: &OrderflowRenderStyle, mark: &AggressionPrimitive) -> bool {
    let pane = if mark.live {
        style.lane_aggression_layer
    } else {
        style.aggression_layer
    };
    if !pane {
        return false;
    }
    if !(style.show_buy && style.show_sell) && mark.buy_share > 0.0 && mark.buy_share < 1.0 {
        return false;
    }
    match mark.side {
        Side::Buy => style.show_buy,
        Side::Sell => style.show_sell,
    }
}

#[cfg(test)]
#[path = "tape_seal_tests.rs"]
mod draws_bubble_tests;
