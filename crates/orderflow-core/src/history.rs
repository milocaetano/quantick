//! Honest, run-length encoded history derived from a synchronized order book.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::mem::size_of;

use quantick_engine::{Side, Trade};
use quantick_orderbook::{
    ApplyOutcome, BookCoverage, BookDelta, BookError, BookSide, BookSnapshot, OrderBook,
};
use rust_decimal::Decimal;

use super::scale::{SessionScale, SummaryScale};
use crate::capture::{BubbleSizeReference, CaptureConfig, CaptureSettings, IntensityMode};
use crate::constants::PRESENCE_INTENSITY;

mod bbo;
mod heat_scale;
mod ingest;
mod openings;
mod packed;
mod print_gaps;
mod queries;
#[cfg(test)]
mod reconcile_tests;
mod runs;
mod settings;
mod tape_range;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod two_hours_tests;
pub use bbo::{BboStep, BboTrail};
pub use heat_scale::HeatScale;
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;
pub use openings::{RecordedOpeningAnchors, RecordedOpenings};
pub(crate) use packed::ClosedRuns;

/// How far, relative to the larger of the two, a bucket's live total may move
/// from its open run's quantity before a new run is cut. Every depth fact read
/// from the runs is exact only to it.
pub const DEPTH_PRECISION: Decimal = Decimal::from_parts(1, 0, 0, false, 1);

/// Resting side represented by a liquidity run.
pub type RestingSide = BookSide;
/// Aggressor side represented by an execution.
pub type AggressorSide = Side;

/// One constant-quantity interval at one aggregated price bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiquidityRun {
    /// Synchronization generation. Runs never cross a generation boundary.
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the exact Decimal price bucket.
    pub price_bucket: Decimal,
    /// Sum of displayed quantities inside the bucket when this run opened.
    /// The live total may drift within the ±10% churn-merge band before a new run is
    /// cut (see `quantity_diverged`): a deliberate, disclosed granularity choice.
    pub quantity: Decimal,
    /// Exchange timestamp at which this value became observable.
    pub start_ms: i64,
    /// Timestamp at which it changed; `None` while this is the current value.
    pub end_ms: Option<i64>,
    /// The run ended because its level slid off the far end of a ladder that
    /// shows a fixed number of levels ([`BookCoverage::Window`]). That is the
    /// end of the observation, not a reduction: what rests there afterwards is unknown.
    pub left_view: bool,
}

/// How old the newest mark on the tape is — or that there is no mark at all.
///
/// Kept apart because "the last print was six seconds ago" and "nothing has printed
/// in the ninety seconds I have been watching" send the reader to different places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapeAge {
    /// A print exists, and it sits this far behind the lane's right edge.
    Behind(i64),
    /// No print has been recorded at all, over this much observed time.
    NothingYet(i64),
}

/// One aggressive execution retained independently from the resting book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aggression {
    pub agg_id: u64,
    pub timestamp_ms: i64,
    pub price: Decimal,
    pub quantity: Decimal,
    /// Taker side.
    pub side: AggressorSide,
    /// Book generation current when the trade was observed, if synchronized.
    pub generation: Option<u64>,
}

/// A contiguous interval known to come from one synchronized book generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageSegment {
    /// Monotonic generation supplied by the feed/controller.
    pub generation: u64,
    /// First synchronized exchange timestamp.
    pub start_ms: i64,
    /// End of this generation, or `None` while it remains current.
    pub end_ms: Option<i64>,
}

/// The book retention or a cap has evicted: recorded from
/// `captured_from_ms`, kept only from `retained_from_ms`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookEviction {
    /// Where the first recorded book began.
    pub captured_from_ms: i64,
    /// The first instant whose book is still kept.
    pub retained_from_ms: i64,
}

/// How much book is held, and what keeps it from being more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookHeld {
    /// Market time from the oldest book held to the newest, gaps included.
    pub span_ms: i64,
    pub limit: HeldLimit,
}

/// What ends the held book at its old side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldLimit {
    /// Nothing: it is held since the recording began.
    Start,
    /// [`CaptureConfig::retention_ms`].
    Retention,
    /// A run, print or byte cap, before retention.
    Memory,
}

/// An interval across which the renderer must not connect liquidity runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverageGap {
    /// Generation before the gap, if any.
    pub from_generation: Option<u64>,
    /// Generation installed after the gap, once known.
    pub to_generation: Option<u64>,
    /// First timestamp known not to have continuous coverage.
    pub start_ms: i64,
    /// First timestamp covered by the replacement snapshot.
    pub end_ms: Option<i64>,
    /// Stable human-readable diagnostic reason.
    pub reason: String,
}

/// An interval whose prints were not recorded: the tape may hold trades
/// there that the history never saw, so a reduction near it has no evidence
/// either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintGap {
    /// First timestamp whose prints were not recorded.
    pub start_ms: i64,
    /// First timestamp recorded again; `None` while recording is stopped.
    pub end_ms: Option<i64>,
    /// Stable diagnostic reason, such as [`PRINTS_OFF`].
    pub reason: String,
}

/// The [`PrintGap::reason`] of prints no consumer asked to record.
pub const PRINTS_OFF: &str = "prints_off";

/// Current synchronization state exposed to the UI/controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryStatus {
    /// No synchronized snapshot has been installed.
    Empty,
    /// A snapshot/delta generation is continuous.
    Synced {
        generation: u64,
        /// Last update id held by the order book.
        last_update_id: Option<u64>,
        /// Latest exchange timestamp recorded for this generation.
        last_event_ms: i64,
    },
    /// Continuity was lost and a fresh snapshot is required.
    Gap {
        /// Last valid generation.
        from_generation: Option<u64>,
        /// Timestamp at which coverage stopped.
        start_ms: i64,
        /// Reason recorded in the coverage gap.
        reason: String,
    },
}

/// Monotonic counters suitable for structured summaries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryCounters {
    /// Successfully installed snapshots.
    pub snapshots: u64,
    /// Non-stale deltas applied.
    pub deltas_applied: u64,
    /// Stale/redundant deltas ignored by the order book.
    pub deltas_stale: u64,
    /// Continuity gaps opened.
    pub gaps: u64,
    pub runs_created: u64,
    /// RLE runs finalized.
    pub runs_closed: u64,
    /// Finalized runs removed by retention or capacity.
    pub runs_evicted: u64,
    pub aggressions_recorded: u64,
    /// Aggressions removed by retention or capacity.
    pub aggressions_evicted: u64,
}

/// Summary of an explicit grouping reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupingReset {
    /// Previous exact bucket width.
    pub previous: Decimal,
    /// Replacement exact bucket width.
    pub current: Decimal,
    /// Finalized and active runs discarded.
    pub dropped_runs: usize,
    pub dropped_aggressions: usize,
}

/// Failure to preserve an honest history.
#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    /// Snapshot/delta rejected by the deterministic order-book core.
    #[error("order-book update rejected: {0}")]
    Book(BookError),
    /// A delta arrived before a synchronized snapshot.
    #[error("depth delta received before snapshot sync")]
    NotSynchronized,
    /// Exchange timestamps must not go backwards within the book stream.
    #[error("book timestamp went backwards: {got_ms} after {last_ms}")]
    BackwardsTimestamp {
        /// Last accepted book timestamp.
        last_ms: i64,
        got_ms: i64,
    },
    /// Every replacement snapshot must use a strictly newer generation.
    #[error("book generation must advance beyond {previous}, got {got}")]
    GenerationNotAdvanced {
        /// Last installed generation.
        previous: u64,
        got: u64,
    },
    /// Price bucket width must be strictly positive.
    #[error("price grouping must be positive, got {0}")]
    InvalidPriceGrouping(Decimal),
    /// A normal config update attempted to reinterpret existing price buckets.
    #[error("price grouping change from {current} to {requested} requires an explicit reset")]
    PriceGroupingResetRequired {
        /// Bucket width currently used by retained runs.
        current: Decimal,
        /// Requested replacement bucket width.
        requested: Decimal,
    },
}

impl From<BookError> for HistoryError {
    fn from(value: BookError) -> Self {
        Self::Book(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum SideKey {
    Bid,
    Ask,
}

impl SideKey {
    fn public(self) -> RestingSide {
        match self {
            Self::Bid => BookSide::Bid,
            Self::Ask => BookSide::Ask,
        }
    }
}

type LevelKey = (SideKey, Decimal);

/// RLE history plus the authoritative current [`OrderBook`].
///
/// A run changes only when the *aggregated bucket total* changes meaningfully
/// (more than ~10% relative, or a level appearing/vanishing — see
/// `quantity_diverged`); smaller churn is absorbed into the open run, whose
/// recorded quantity stays the value observed when it opened. Reductions read
/// these runs, so they are exact only to that band ([`DEPTH_PRECISION`]).
/// Closed runs are bounded and held packed (`packed`); active levels are retained separately so a
/// capacity limit can never corrupt the current book view.
#[derive(Debug, Clone)]
pub struct LiquidityHistory<C: CaptureSettings = CaptureConfig> {
    config: C,
    /// [`CaptureSettings::capture`] of `config`, kept beside it.
    capture: CaptureConfig,
    book: OrderBook,
    generation: Option<u64>,
    last_generation: Option<u64>,
    latest_book_ms: Option<i64>,
    /// Most recent accepted print timestamp.
    ///
    /// The tape's own clock, so a feed that streams trades and no depth still has a
    /// live edge: a tape drawn from prints is anchored by prints.
    latest_print_ms: Option<i64>,
    /// First instant any stream reached this history — the zero an
    /// observation window is measured from when the tape has no print of its own.
    first_stream_ms: Option<i64>,
    /// [`Self::earliest_recorded_ms`].
    earliest_stream_ms: Option<i64>,
    opening_bursts: RecordedOpenings,
    /// The newest timestamp among the prints retention or a cap has evicted:
    /// every print at or before it may be gone, none after it is.
    evicted_through_ms: Option<i64>,
    /// The latest end among the runs retention or a cap has evicted.
    runs_evicted_through_ms: Option<i64>,
    /// [`Self::truncated_through_ms`].
    truncated_through_ms: Option<i64>,
    /// [`Self::book_eviction`]: where the recorded book began, and the first
    /// instant whose book retention or a cap has kept.
    book_eviction: Option<BookEviction>,
    /// The latest instant a run or byte cap cut the book at, which tells its
    /// cuts from retention's.
    memory_cut_ms: Option<i64>,
    /// The print count cap leaves every print at or after this instant: the
    /// drawn tape's live half (`protect_prints_from`).
    protected_from_ms: Option<i64>,
    archived: ClosedRuns,
    active: BTreeMap<LevelKey, LiquidityRun>,
    /// Levels the book held on each side (bids, asks) when it was last
    /// reconciled: what tells a ladder that slid from one that thinned.
    side_levels: (usize, usize),
    aggressions: VecDeque<Aggression>,
    /// Index-aligned with `aggressions`: the newest timestamp among that
    /// print and every print recorded before it. Non-decreasing even where
    /// the tape is not, so [`Self::aggressions_since`] can bisect it. Eight bytes a
    /// print; an evicted print can only make a cut walk more, never less. Left out of
    /// `approximate_history_bytes` so the byte cap is unaffected.
    aggression_max_ms: VecDeque<i64>,
    scale: SessionScale,
    summary_scale: SummaryScale,
    coverage: VecDeque<CoverageSegment>,
    gaps: VecDeque<CoverageGap>,
    pending_gap: Option<usize>,
    /// Intervals whose prints were not recorded, oldest first; the last may
    /// be open.
    print_gaps: VecDeque<PrintGap>,
    counters: HistoryCounters,
    /// [`Self::epoch`].
    epoch: u64,
    /// The book's best bid and ask over time ([`BboTrail`]). Its bytes are left out of
    /// `approximate_history_bytes`, like `aggression_max_ms`; retention and the cap
    /// prune it beside the runs.
    bbo: BboTrail,
    /// The heat scale in force over book time ([`Self::heat_scale_at`]); pruned
    /// beside the runs and left out of `approximate_history_bytes`.
    heat_scales: heat_scale::HeatScaleLog,
}

impl<C: CaptureSettings> LiquidityHistory<C> {
    /// Construct empty history from sanitized settings.
    #[must_use]
    pub fn new(config: C) -> Self {
        let config = config.sanitized();
        let capture = config.capture();
        Self {
            scale: SessionScale::new(capture.price_grouping, capture.bubble_cluster_ms),
            summary_scale: SummaryScale::new(capture.price_grouping),
            config,
            capture,
            book: OrderBook::new(),
            generation: None,
            last_generation: None,
            latest_book_ms: None,
            latest_print_ms: None,
            first_stream_ms: None,
            earliest_stream_ms: None,
            opening_bursts: RecordedOpenings::default(),
            evicted_through_ms: None,
            runs_evicted_through_ms: None,
            truncated_through_ms: None,
            book_eviction: None,
            memory_cut_ms: None,
            protected_from_ms: None,
            archived: ClosedRuns::default(),
            active: BTreeMap::new(),
            side_levels: (0, 0),
            aggressions: VecDeque::new(),
            aggression_max_ms: VecDeque::new(),
            coverage: VecDeque::new(),
            gaps: VecDeque::new(),
            pending_gap: None,
            print_gaps: VecDeque::new(),
            counters: HistoryCounters::default(),
            epoch: 0,
            bbo: BboTrail::default(),
            heat_scales: heat_scale::HeatScaleLog::default(),
        }
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;
