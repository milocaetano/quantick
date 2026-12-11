//! Honest, run-length encoded history derived from a synchronized order book.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::mem::size_of;

use quantick_engine::{Side, Trade};
use quantick_orderbook::{
    ApplyOutcome, BookCoverage, BookDelta, BookError, BookSide, BookSnapshot, OrderBook,
};
use rust_decimal::Decimal;

use super::config::{BubbleSizeReference, HeatmapConfig};
use super::scale::{SessionScale, SummaryScale};

mod bbo;
mod openings;
#[cfg(test)]
mod reconcile_tests;
mod tape_range;
#[cfg(test)]
pub(crate) use bbo::tests::fixture as bbo_fixture;
pub use bbo::{BboStep, BboTrail};
pub use openings::{RecordedOpeningAnchors, RecordedOpenings};

/// Resting side represented by a liquidity run.
pub type RestingSide = BookSide;
/// Aggressor side represented by an execution.
pub type AggressorSide = Side;

/// One constant-quantity interval at one aggregated price bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug)]
pub enum HistoryError {
    /// Snapshot/delta rejected by the deterministic order-book core.
    Book(BookError),
    /// A delta arrived before a synchronized snapshot.
    NotSynchronized,
    /// Exchange timestamps must not go backwards within the book stream.
    BackwardsTimestamp {
        /// Last accepted book timestamp.
        last_ms: i64,
        got_ms: i64,
    },
    /// Every replacement snapshot must use a strictly newer generation.
    GenerationNotAdvanced {
        /// Last installed generation.
        previous: u64,
        got: u64,
    },
    /// Price bucket width must be strictly positive.
    InvalidPriceGrouping(Decimal),
    /// A normal config update attempted to reinterpret existing price buckets.
    PriceGroupingResetRequired {
        /// Bucket width currently used by retained runs.
        current: Decimal,
        /// Requested replacement bucket width.
        requested: Decimal,
    },
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Book(error) => write!(f, "order-book update rejected: {error}"),
            Self::NotSynchronized => write!(f, "depth delta received before snapshot sync"),
            Self::BackwardsTimestamp { last_ms, got_ms } => {
                write!(f, "book timestamp went backwards: {got_ms} after {last_ms}")
            }
            Self::GenerationNotAdvanced { previous, got } => {
                write!(
                    f,
                    "book generation must advance beyond {previous}, got {got}"
                )
            }
            Self::InvalidPriceGrouping(grouping) => {
                write!(f, "price grouping must be positive, got {grouping}")
            }
            Self::PriceGroupingResetRequired { current, requested } => write!(
                f,
                "price grouping change from {current} to {requested} requires an explicit reset"
            ),
        }
    }
}

impl std::error::Error for HistoryError {}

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
/// recorded quantity stays the value observed when it opened.
/// Closed runs are bounded; active levels are retained separately so a
/// capacity limit can never corrupt the current book view.
#[derive(Debug, Clone)]
pub struct LiquidityHistory {
    config: HeatmapConfig,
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
    opening_bursts: RecordedOpenings,
    /// The newest timestamp among the prints retention or a cap has evicted:
    /// every print at or before it may be gone, none after it is.
    evicted_through_ms: Option<i64>,
    /// The latest end among the runs retention or a cap has evicted.
    runs_evicted_through_ms: Option<i64>,
    /// [`Self::book_eviction`]: where the recorded book began, and the first
    /// instant whose book retention or a cap has kept.
    book_eviction: Option<BookEviction>,
    /// The print count cap leaves every print at or after this instant: the
    /// drawn tape's live half (`protect_prints_from`).
    protected_from_ms: Option<i64>,
    archived: VecDeque<LiquidityRun>,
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
    counters: HistoryCounters,
    /// The book's best bid and ask over time ([`BboTrail`]). Its bytes are left out of
    /// `approximate_history_bytes`, like `aggression_max_ms`; retention and the cap
    /// prune it beside the runs.
    bbo: BboTrail,
}

impl LiquidityHistory {
    /// Construct empty history from sanitized settings.
    #[must_use]
    pub fn new(config: HeatmapConfig) -> Self {
        let config = config.sanitized();
        Self {
            scale: SessionScale::new(config.price_grouping, config.bubble_cluster_ms),
            summary_scale: SummaryScale::new(config.price_grouping),
            config,
            book: OrderBook::new(),
            generation: None,
            last_generation: None,
            latest_book_ms: None,
            latest_print_ms: None,
            first_stream_ms: None,
            opening_bursts: RecordedOpenings::default(),
            evicted_through_ms: None,
            runs_evicted_through_ms: None,
            book_eviction: None,
            protected_from_ms: None,
            archived: VecDeque::new(),
            active: BTreeMap::new(),
            side_levels: (0, 0),
            aggressions: VecDeque::new(),
            aggression_max_ms: VecDeque::new(),
            coverage: VecDeque::new(),
            gaps: VecDeque::new(),
            pending_gap: None,
            counters: HistoryCounters::default(),
            bbo: BboTrail::default(),
        }
    }

    #[must_use]
    pub fn config(&self) -> &HeatmapConfig {
        &self.config
    }

    /// Apply non-structural settings and retention limits immediately.
    ///
    /// Changing `price_grouping` is rejected because retained runs are encoded
    /// in the old bucket space. Use
    /// [`reset_price_grouping`](Self::reset_price_grouping) first.
    pub fn update_config(&mut self, config: HeatmapConfig) -> Result<(), HistoryError> {
        let next = config.sanitized();
        if next.price_grouping != self.config.price_grouping {
            return Err(HistoryError::PriceGroupingResetRequired {
                current: self.config.price_grouping,
                requested: next.price_grouping,
            });
        }
        // A new clustering window changes what "one cluster" means, so the
        // session scale restarts from the prints still retained (evicted prints cannot
        // be replayed). Other settings leave the scale alone: it is an accumulation.
        if next.bubble_cluster_ms != self.config.bubble_cluster_ms {
            let mut scale = SessionScale::new(next.price_grouping, next.bubble_cluster_ms);
            for trade in &self.aggressions {
                scale.record(trade.timestamp_ms, trade.price, trade.quantity, trade.side);
            }
            self.scale = scale;
        }
        self.config = next;
        if let Some(now_ms) = self.latest_book_ms {
            self.prune(now_ms);
        } else if let Some(now_ms) = self.aggressions.back().map(|trade| trade.timestamp_ms) {
            self.prune(now_ms);
        }
        Ok(())
    }

    #[must_use]
    pub fn book(&self) -> &OrderBook {
        &self.book
    }

    /// Current status for a UI badge or structured summary.
    #[must_use]
    pub fn status(&self) -> HistoryStatus {
        if let Some(index) = self.pending_gap
            && let Some(gap) = self.gaps.get(index)
        {
            return HistoryStatus::Gap {
                from_generation: gap.from_generation,
                start_ms: gap.start_ms,
                reason: gap.reason.clone(),
            };
        }
        match (self.generation, self.latest_book_ms) {
            (Some(generation), Some(last_event_ms)) => HistoryStatus::Synced {
                generation,
                last_update_id: self.book.last_update_id(),
                last_event_ms,
            },
            _ => HistoryStatus::Empty,
        }
    }

    #[must_use]
    pub fn counters(&self) -> HistoryCounters {
        self.counters
    }

    /// Whether a generation is open: a snapshot installed and no gap since.
    #[must_use]
    pub fn is_synchronized(&self) -> bool {
        self.generation.is_some()
    }

    /// Most recent accepted book timestamp.
    #[must_use]
    pub fn latest_book_ms(&self) -> Option<i64> {
        self.latest_book_ms
    }

    /// Most recent accepted print timestamp.
    ///
    /// Separate from [`latest_ms`](Self::latest_ms) so a caller can tell which clock moved.
    #[must_use]
    pub fn latest_print_ms(&self) -> Option<i64> {
        self.latest_print_ms
    }

    /// The newest instant any recorded stream has reached — book or tape.
    ///
    /// What the live edge is measured from: a chart fed by only one stream still has a now.
    #[must_use]
    pub fn latest_ms(&self) -> Option<i64> {
        match (self.latest_book_ms, self.latest_print_ms) {
            (Some(book), Some(print_ms)) => Some(book.max(print_ms)),
            (book, print_ms) => book.or(print_ms),
        }
    }

    /// How far the newest print sits behind the instant the chart calls now.
    ///
    /// The live lane's right edge is [`latest_ms`](Self::latest_ms), the newer of two
    /// independent clocks, while bubbles are placed by the print clock alone; once this
    /// gap exceeds the lane's window the tape looks empty. A quiet market and a delivery
    /// backlog both produce it, so it is reported rather than smoothed away. `None` when
    /// the two clocks agree or one has yet to move.
    ///
    /// A distance between two *venue* clocks, never staleness against this machine's: a
    /// dead session freezes it (`Tab::tape_age_at` answers whether anything still arrives).
    #[must_use]
    pub fn tape_age(&self) -> Option<TapeAge> {
        let book = self.latest_book_ms?;
        match self.latest_print_ms {
            Some(print_ms) => book
                .checked_sub(print_ms)
                .filter(|age| *age > 0)
                .map(TapeAge::Behind),
            // A book streaming and not one print: the only honest measure left is how
            // long the tape has been watched. Every restart and symbol switch lands here.
            None => self
                .first_stream_ms
                .and_then(|start| book.checked_sub(start))
                .filter(|watched| *watched > 0)
                .map(TapeAge::NothingYet),
        }
    }

    /// Keep every print at or after `from_ms` past the print count cap
    /// ([`HeatmapConfig::max_aggressions`]); retention and the byte cap
    /// ([`HeatmapConfig::max_history_bytes`]) still apply.
    ///
    /// The worker protects the live half of the drawn tape: a count cap a
    /// busy book outruns inside the window would evict prints from the
    /// tape's front on every delta, so the tape could never continue its
    /// sealed cells. Takes effect at the next record.
    pub fn protect_prints_from(&mut self, from_ms: Option<i64>) {
        self.protected_from_ms = from_ms;
    }

    /// The newest timestamp among the prints evicted so far — by retention, a
    /// cap or a price-grouping reset: a print at or before it may be gone, and
    /// none after it is. `None` until the first eviction.
    #[must_use]
    pub fn evicted_through_ms(&self) -> Option<i64> {
        self.evicted_through_ms
    }

    /// The latest end among the closed runs retention or a cap evicted:
    /// the history after it is whole. `None` until the first eviction.
    #[must_use]
    pub fn runs_evicted_through_ms(&self) -> Option<i64> {
        self.runs_evicted_through_ms
    }

    /// Where the recorded book began and where what is kept of it begins,
    /// once retention or a cap has evicted part of it: the book between the
    /// two was recorded and is gone, never an empty book. `None` until the
    /// first eviction.
    #[must_use]
    pub fn book_eviction(&self) -> Option<BookEviction> {
        self.book_eviction
    }

    /// The first instant any stream reached this history: nothing before it
    /// was recorded, so a window that starts earlier is incomplete.
    #[must_use]
    pub fn recorded_from_ms(&self) -> Option<i64> {
        self.first_stream_ms
    }

    /// Oldest timestamp still renderable under the configured retention
    /// window. Archived runs keep their original metadata; callers clip them to this
    /// floor instead of rewriting the archive on every depth update.
    #[must_use]
    pub fn retention_start_ms(&self) -> Option<i64> {
        self.latest_book_ms
            .map(|latest| latest.saturating_sub(self.config.retention_ms))
    }

    /// Number of finalized runs.
    #[must_use]
    pub fn archived_run_count(&self) -> usize {
        self.archived.len()
    }

    /// Number of currently non-zero aggregated levels.
    #[must_use]
    pub fn active_level_count(&self) -> usize {
        self.active.len()
    }

    /// Approximate bytes used by the bounded event history — plus the session
    /// scale, which is the one accumulation retention does *not* bound.
    #[must_use]
    pub fn approximate_history_bytes(&self) -> usize {
        self.archived.len() * size_of::<LiquidityRun>()
            + self.aggressions.len() * size_of::<Aggression>()
            + self.scale.approximate_bytes()
            + self.summary_scale.approximate_bytes()
    }

    /// The book's best bid and ask over time, one step per change.
    #[must_use]
    pub fn bbo(&self) -> &BboTrail {
        &self.bbo
    }

    /// Finalized runs followed by active runs (`end_ms == None`).
    pub fn runs(&self) -> impl Iterator<Item = &LiquidityRun> {
        self.archived.iter().chain(self.active.values())
    }

    /// The runs finalized after the first `closed` this history finalized
    /// ([`HistoryCounters::runs_closed`]), oldest first; `None` when one of
    /// them is already evicted, so a reader that folds runs once refolds.
    #[must_use]
    pub fn runs_closed_since(&self, closed: u64) -> Option<impl Iterator<Item = &LiquidityRun>> {
        let new = usize::try_from(self.counters.runs_closed.checked_sub(closed)?).ok()?;
        let from = self.archived.len().checked_sub(new)?;
        Some(self.archived.range(from..))
    }

    /// The runs still open: one per side and bucket of the current book.
    pub fn open_runs(&self) -> impl Iterator<Item = &LiquidityRun> {
        self.active.values()
    }

    /// Runs intersecting `[start_ms, end_ms)` after applying the retention
    /// floor.
    /// Closed runs are appended in non-decreasing end-time order, so a binary
    /// search skips history that ended before the visible chart window. Active
    /// runs are always checked because they have no final end timestamp yet.
    pub fn runs_intersecting(
        &self,
        start_ms: i64,
        end_ms: i64,
    ) -> impl Iterator<Item = &LiquidityRun> {
        let effective_start = self
            .retention_start_ms()
            .map_or(start_ms, |retained| start_ms.max(retained));
        let mut low = 0;
        let mut high = self.archived.len();
        while low < high {
            let middle = low + (high - low) / 2;
            let run_end = self
                .archived
                .get(middle)
                .and_then(|run| run.end_ms)
                .unwrap_or(i64::MAX);
            if run_end <= effective_start {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let latest_ms = self.latest_book_ms.unwrap_or(end_ms);
        let valid_window = end_ms > effective_start;
        self.archived
            .iter()
            .skip(low)
            .chain(self.active.values())
            .filter(move |run| {
                let run_end = run.end_ms.unwrap_or(latest_ms);
                valid_window && run.start_ms < end_ms && run_end > effective_start
            })
    }

    /// Retained aggressive executions.
    pub fn aggressions(&self) -> impl Iterator<Item = &Aggression> {
        self.aggressions.iter()
    }

    /// Retained aggressive executions from the first one a caller cutting at
    /// `from_ms` must look at: every print at or after `from_ms` is in it, and
    /// the caller still filters by time.
    /// It starts at the first print whose running newest timestamp reaches `from_ms`
    /// (bisection), so a late-delivered print can neither hide one behind it nor turn the
    /// bisection off. A per-frame cut costs what it keeps, not what is retained.
    pub fn aggressions_since(&self, from_ms: i64) -> impl Iterator<Item = &Aggression> {
        let start = self
            .aggression_max_ms
            .partition_point(|&newest| newest < from_ms);
        self.aggressions.range(start..)
    }

    #[must_use]
    pub fn aggression_count(&self) -> usize {
        self.aggressions.len()
    }

    /// Quantity that maps to a full-size bubble, on the session print scale.
    ///
    /// The automatic modes read the scale accumulated since the session (or last
    /// structural reset) began, ignoring viewport and retention ([`SessionScale`]).
    /// `Fixed` reads the quantity the user pinned.
    #[must_use]
    pub fn bubble_size_reference(&self) -> Decimal {
        match self.config.bubbles.size_reference {
            BubbleSizeReference::VisibleP99 => self.scale.p99(),
            BubbleSizeReference::VisibleMax => self.scale.max(),
            BubbleSizeReference::Fixed => self
                .config
                .bubbles
                .fixed_reference_decimal()
                .unwrap_or_default(),
        }
    }

    /// Quantity that maps to a full-size summary pie, on the session scale of
    /// per-minute level totals (see [`SummaryScale`]); `Fixed` reads the pinned quantity.
    #[must_use]
    pub fn bubble_summary_reference(&self) -> Decimal {
        match self.config.bubbles.size_reference {
            BubbleSizeReference::VisibleP99 => self.summary_scale.p99(),
            BubbleSizeReference::VisibleMax => self.summary_scale.max(),
            BubbleSizeReference::Fixed => self
                .config
                .bubbles
                .fixed_reference_decimal()
                .unwrap_or_default(),
        }
    }

    /// Continuous synchronized intervals.
    pub fn coverage_segments(&self) -> impl Iterator<Item = &CoverageSegment> {
        self.coverage.iter()
    }

    /// Explicit intervals that must remain visually disconnected.
    pub fn coverage_gaps(&self) -> impl Iterator<Item = &CoverageGap> {
        self.gaps.iter()
    }

    /// Install a full snapshot and open `generation`.
    ///
    /// Coverage starts at this call's timestamp, never before it. Replacing an
    /// already synchronized generation automatically inserts a gap unless the
    /// caller already opened one with [`mark_gap`](Self::mark_gap).
    pub fn install_snapshot(
        &mut self,
        timestamp_ms: i64,
        generation: u64,
        snapshot: BookSnapshot,
    ) -> Result<(), HistoryError> {
        self.ensure_timestamp(timestamp_ms)?;
        if let Some(previous) = self.last_generation
            && generation <= previous
        {
            return Err(HistoryError::GenerationNotAdvanced {
                previous,
                got: generation,
            });
        }

        // Validate into a fresh core first. A bad replacement cannot damage the
        // last honest generation.
        let mut next_book = OrderBook::new();
        next_book.install_snapshot(snapshot)?;

        if self.generation.is_some() && self.pending_gap.is_none() {
            let gap_start = self.latest_book_ms.unwrap_or(timestamp_ms);
            self.open_gap(gap_start, "snapshot_replaced".to_owned());
        }

        self.book = next_book;
        self.generation = Some(generation);
        self.last_generation = Some(generation);
        self.latest_book_ms = Some(timestamp_ms);
        self.first_stream_ms.get_or_insert(timestamp_ms);
        self.complete_pending_gap(timestamp_ms, generation);
        self.coverage.push_back(CoverageSegment {
            generation,
            start_ms: timestamp_ms,
            end_ms: None,
        });
        self.start_from_current_book(timestamp_ms, generation);
        self.bbo.observe(timestamp_ms, Some(generation), &self.book);
        self.counters.snapshots += 1;
        self.prune(timestamp_ms);
        Ok(())
    }

    /// Apply one already-sequenced delta through the deterministic core.
    ///
    /// A core rejection opens a gap and clears the live projection. A new
    /// snapshot is then required; no run is silently connected across it.
    pub fn apply_delta(
        &mut self,
        timestamp_ms: i64,
        delta: &BookDelta,
    ) -> Result<ApplyOutcome, HistoryError> {
        self.ensure_timestamp(timestamp_ms)?;
        let Some(generation) = self.generation else {
            return Err(HistoryError::NotSynchronized);
        };

        let outcome = match self.book.apply_delta(delta) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.open_gap(timestamp_ms, "orderbook_apply_error".to_owned());
                return Err(HistoryError::Book(error));
            }
        };

        self.latest_book_ms = Some(timestamp_ms);
        self.first_stream_ms.get_or_insert(timestamp_ms);
        match outcome {
            ApplyOutcome::Stale { .. } => self.counters.deltas_stale += 1,
            // A confirmation changes no level: the clock above is all that
            // moves, and open runs end at it, so the whole book is not
            // re-aggregated for nothing.
            ApplyOutcome::Applied {
                changed_levels: 0, ..
            } => self.counters.deltas_applied += 1,
            ApplyOutcome::Applied { .. } => {
                self.reconcile_touched(timestamp_ms, generation, delta);
                self.bbo.observe(timestamp_ms, Some(generation), &self.book);
                self.counters.deltas_applied += 1;
            }
        }
        self.prune(timestamp_ms);
        Ok(outcome)
    }

    /// Stop the current generation at `timestamp_ms` and require a new snapshot.
    pub fn mark_gap(
        &mut self,
        timestamp_ms: i64,
        reason: impl Into<String>,
    ) -> Result<(), HistoryError> {
        self.ensure_timestamp(timestamp_ms)?;
        self.open_gap(timestamp_ms, reason.into());
        self.prune(timestamp_ms);
        Ok(())
    }

    /// Retain one trade for the aggression overlay without touching the book.
    pub fn record_aggression(&mut self, trade: &Trade) {
        self.opening_bursts.observe(trade.timestamp_ms);
        self.scale
            .record(trade.timestamp_ms, trade.price, trade.quantity, trade.side);
        self.summary_scale
            .record(trade.timestamp_ms, trade.price, trade.quantity);
        let newest = self
            .aggression_max_ms
            .back()
            .map_or(trade.timestamp_ms, |&newest| newest.max(trade.timestamp_ms));
        self.aggression_max_ms.push_back(newest);
        self.aggressions.push_back(Aggression {
            agg_id: trade.agg_id,
            timestamp_ms: trade.timestamp_ms,
            price: trade.price,
            quantity: trade.quantity,
            side: trade.side,
            generation: self.generation,
        });
        self.counters.aggressions_recorded += 1;
        self.latest_print_ms = Some(
            self.latest_print_ms
                .map_or(trade.timestamp_ms, |latest| latest.max(trade.timestamp_ms)),
        );
        self.first_stream_ms.get_or_insert(trade.timestamp_ms);
        let prune_at = self.latest_book_ms.map_or(trade.timestamp_ms, |book_ms| {
            book_ms.max(trade.timestamp_ms)
        });
        self.prune(prune_at);
    }

    /// First recorded 100 ms window per recent UTC date. Book events, viewport
    /// changes, retention and capture regrouping never redefine a day's first print.
    pub fn opening_bursts(&self) -> &[i64] {
        self.opening_bursts.windows()
    }

    /// Explicitly discard all history before changing the exact price bucket.
    ///
    /// There is intentionally no ordinary grouping setter: old RLE runs cannot
    /// be reinterpreted under a different bucket width.
    pub fn reset_price_grouping(
        &mut self,
        grouping: Decimal,
    ) -> Result<GroupingReset, HistoryError> {
        self.change_price_grouping(grouping, false)
    }

    /// Rebuild capture buckets while retaining the tape's exact executions.
    /// Automatic inference can arrive after the opening burst but before L2.
    pub(crate) fn resize_capture_grouping(
        &mut self,
        grouping: Decimal,
    ) -> Result<GroupingReset, HistoryError> {
        self.change_price_grouping(grouping, true)
    }

    fn change_price_grouping(
        &mut self,
        grouping: Decimal,
        preserve_tape: bool,
    ) -> Result<GroupingReset, HistoryError> {
        if grouping <= Decimal::ZERO {
            return Err(HistoryError::InvalidPriceGrouping(grouping));
        }
        let reset = GroupingReset {
            previous: self.config.price_grouping,
            current: grouping,
            dropped_runs: self.runs().count(),
            dropped_aggressions: if preserve_tape {
                0
            } else {
                self.aggressions.len()
            },
        };
        self.config.price_grouping = grouping;
        self.scale = SessionScale::new(grouping, self.config.bubble_cluster_ms);
        self.summary_scale = SummaryScale::new(grouping);
        self.book = OrderBook::new();
        self.generation = None;
        self.latest_book_ms = None;
        if preserve_tape {
            // Raw prices, quantities, sides and provenance never depended on
            // the capture grid. Only the bucketed scale accumulators did.
            for trade in &self.aggressions {
                self.scale
                    .record(trade.timestamp_ms, trade.price, trade.quantity, trade.side);
                self.summary_scale
                    .record(trade.timestamp_ms, trade.price, trade.quantity);
            }
        } else {
            self.latest_print_ms = None;
            self.first_stream_ms = None;
            // Every print goes, so the horizon moves to the newest of them.
            if let Some(&newest) = self.aggression_max_ms.back() {
                self.evicted_through_ms =
                    Some(self.evicted_through_ms.map_or(newest, |h| h.max(newest)));
            }
            self.aggressions.clear();
            self.aggression_max_ms.clear();
        }
        self.archived.clear();
        self.active.clear();
        self.bbo.clear();
        self.coverage.clear();
        self.book_eviction = None;
        self.gaps.clear();
        self.pending_gap = None;
        Ok(reset)
    }

    fn ensure_timestamp(&self, timestamp_ms: i64) -> Result<(), HistoryError> {
        if let Some(last_ms) = self.latest_book_ms
            && timestamp_ms < last_ms
        {
            return Err(HistoryError::BackwardsTimestamp {
                last_ms,
                got_ms: timestamp_ms,
            });
        }
        Ok(())
    }

    fn open_gap(&mut self, timestamp_ms: i64, reason: String) {
        if self.pending_gap.is_some() {
            return;
        }
        self.close_all_active(timestamp_ms);
        if let Some(segment) = self.coverage.back_mut()
            && segment.end_ms.is_none()
        {
            segment.end_ms = Some(timestamp_ms);
        }
        let from_generation = self.generation.take();
        self.book = OrderBook::new();
        self.bbo.observe(timestamp_ms, None, &self.book);
        self.latest_book_ms = Some(timestamp_ms);
        self.first_stream_ms.get_or_insert(timestamp_ms);
        self.gaps.push_back(CoverageGap {
            from_generation,
            to_generation: None,
            start_ms: timestamp_ms,
            end_ms: None,
            reason,
        });
        self.pending_gap = Some(self.gaps.len() - 1);
        self.counters.gaps += 1;
    }

    fn complete_pending_gap(&mut self, timestamp_ms: i64, generation: u64) {
        if let Some(index) = self.pending_gap.take()
            && let Some(gap) = self.gaps.get_mut(index)
        {
            gap.end_ms = Some(timestamp_ms);
            gap.to_generation = Some(generation);
        }
    }

    fn close_all_active(&mut self, timestamp_ms: i64) {
        let active = std::mem::take(&mut self.active);
        for (_, mut run) in active {
            run.end_ms = Some(timestamp_ms);
            self.archive_run(run);
        }
    }

    fn archive_run(&mut self, run: LiquidityRun) {
        let end_ms = run
            .end_ms
            .expect("only finalized liquidity runs are archived");
        debug_assert!(
            self.archived
                .back()
                .and_then(|previous| previous.end_ms)
                .is_none_or(|previous_end| previous_end <= end_ms),
            "archived runs must remain ordered by end time"
        );
        self.archived.push_back(run);
        self.counters.runs_closed += 1;
    }

    fn start_from_current_book(&mut self, timestamp_ms: i64, generation: u64) {
        debug_assert!(self.active.is_empty());
        self.side_levels = (self.book.bids().len(), self.book.asks().len());
        for (key, quantity) in aggregate_book(&self.book, self.config.price_grouping) {
            self.active.insert(
                key,
                LiquidityRun {
                    generation,
                    side: key.0.public(),
                    price_bucket: key.1,
                    quantity,
                    start_ms: timestamp_ms,
                    end_ms: None,
                    left_view: false,
                },
            );
            self.counters.runs_created += 1;
        }
    }

    /// Reconcile the runs of the buckets `delta` touched against the book it
    /// was just applied to.
    ///
    /// The book changes only at the delta's prices, so every other bucket keeps
    /// its total and its run: the outcome equals re-aggregating the whole book
    /// (`reconcile_tests` proves it) without walking a full-depth ladder per update.
    /// The view edge only labels a vanished run, so a moved edge re-reads nothing
    /// the delta left alone. Touched keys are visited in key order, the order a
    /// full pass archives them in.
    fn reconcile_touched(&mut self, timestamp_ms: i64, generation: u64, delta: &BookDelta) {
        let grouping = self.config.price_grouping;
        let touched: BTreeSet<LevelKey> = delta
            .bids()
            .iter()
            .map(|level| (SideKey::Bid, bucket_of(level.price(), grouping)))
            .chain(
                delta
                    .asks()
                    .iter()
                    .map(|level| (SideKey::Ask, bucket_of(level.price(), grouping))),
            )
            .collect();
        let view = ViewEdge::of(&self.book, self.side_levels, grouping);
        self.side_levels = (self.book.bids().len(), self.book.asks().len());

        for key in touched {
            let current = bucket_total(&self.book, key, grouping);
            let changed = match (self.active.get(&key), current) {
                (Some(run), Some((_, quantity))) => quantity_diverged(run.quantity, quantity),
                (None, None) => false,
                _ => true,
            };
            if !changed {
                continue;
            }
            if let Some(mut run) = self.active.remove(&key) {
                run.end_ms = Some(timestamp_ms);
                run.left_view = current.is_none() && view.is_past(key);
                self.archive_run(run);
            }
            if let Some((bucket, quantity)) = current {
                self.active.insert(
                    (key.0, bucket),
                    LiquidityRun {
                        generation,
                        side: key.0.public(),
                        price_bucket: bucket,
                        quantity,
                        start_ms: timestamp_ms,
                        end_ms: None,
                        left_view: false,
                    },
                );
                self.counters.runs_created += 1;
            }
        }
    }

    fn prune(&mut self, now_ms: i64) {
        let cutoff = now_ms.saturating_sub(self.config.retention_ms);
        self.truncate_before(cutoff);

        while self.archived.len() > self.config.max_history_runs {
            let Some(end_ms) = self.archived.front().and_then(|run| run.end_ms) else {
                break;
            };
            self.truncate_before(end_ms);
        }
        while self.aggressions.len() > self.config.max_aggressions
            && self.aggressions.front().is_some_and(|trade| {
                self.protected_from_ms
                    .is_none_or(|protected| trade.timestamp_ms < protected)
            })
        {
            self.pop_aggression_front();
        }

        while self.approximate_history_bytes() > self.config.max_history_bytes {
            let run_time = self.archived.front().and_then(|run| run.end_ms);
            let aggression_time = self.aggressions.front().map(|trade| trade.timestamp_ms);
            match (run_time, aggression_time) {
                (Some(run), Some(trade)) if trade < run => self.pop_aggression_front(),
                (Some(run), _) => self.truncate_before(run),
                (None, Some(_)) => self.pop_aggression_front(),
                (None, None) => break,
            }
        }
    }

    fn truncate_before(&mut self, cutoff: i64) {
        if let Some(front) = self
            .coverage
            .front()
            .filter(|front| front.start_ms < cutoff)
        {
            let captured_from_ms = self
                .book_eviction
                .map_or(front.start_ms, |eviction| eviction.captured_from_ms);
            let retained_from_ms = self
                .book_eviction
                .map_or(cutoff, |eviction| eviction.retained_from_ms.max(cutoff));
            self.book_eviction = Some(BookEviction {
                captured_from_ms,
                retained_from_ms,
            });
        }
        while self
            .archived
            .front()
            .and_then(|run| run.end_ms)
            .is_some_and(|end| end <= cutoff)
        {
            if let Some(end_ms) = self.archived.pop_front().and_then(|run| run.end_ms) {
                self.runs_evicted_through_ms = self.runs_evicted_through_ms.max(Some(end_ms));
            }
            self.counters.runs_evicted += 1;
        }
        for run in self.active.values_mut() {
            run.start_ms = run.start_ms.max(cutoff);
        }
        self.bbo.truncate_before(cutoff);

        while self
            .aggressions
            .front()
            .is_some_and(|trade| trade.timestamp_ms < cutoff)
        {
            self.pop_aggression_front();
        }

        while self
            .coverage
            .front()
            .and_then(|segment| segment.end_ms)
            .is_some_and(|end| end <= cutoff)
        {
            self.coverage.pop_front();
        }
        if let Some(segment) = self.coverage.front_mut() {
            segment.start_ms = segment.start_ms.max(cutoff);
        }

        while self
            .gaps
            .front()
            .and_then(|gap| gap.end_ms)
            .is_some_and(|end| end <= cutoff)
        {
            self.gaps.pop_front();
            self.pending_gap = self.pending_gap.map(|index| index.saturating_sub(1));
        }
        if let Some(gap) = self.gaps.front_mut() {
            gap.start_ms = gap.start_ms.max(cutoff);
        }
    }

    fn pop_aggression_front(&mut self) {
        if let Some(evicted) = self.aggressions.pop_front() {
            self.evicted_through_ms = Some(
                self.evicted_through_ms
                    .map_or(evicted.timestamp_ms, |horizon| {
                        horizon.max(evicted.timestamp_ms)
                    }),
            );
            self.aggression_max_ms.pop_front();
            self.counters.aggressions_evicted += 1;
        }
    }
}

/// Whether a bucket's displayed quantity moved enough from its open run's value
/// to warrant a new run. A relative threshold collapses the book's constant
/// small churn into stable bands: one run per meaningful change, not per depth update,
/// which is both the dominant projection cost and the "mosaic" look on a dense book.
fn quantity_diverged(run_quantity: Decimal, book_quantity: Decimal) -> bool {
    if run_quantity == book_quantity {
        return false;
    }
    if run_quantity <= Decimal::ZERO || book_quantity <= Decimal::ZERO {
        return true; // a level appeared or fully vanished — always a boundary
    }
    let hi = run_quantity.max(book_quantity);
    let lo = run_quantity.min(book_quantity);
    (hi - lo) * Decimal::from(10) > hi // > ~10% relative change
}

/// Where a sliding ladder's view ends on each side after an update, when a
/// level missing past that end left the view rather than the book.
///
/// Only a [`BookCoverage::Window`] source has such an end. A side holding as many
/// levels as before is still full, so a bucket wholly past its outermost level was
/// pushed out; a side that got shallower had room, so its reductions stay observed.
/// The edge is read off the whole book, never off a visible slice of it.
#[derive(Debug, Clone, Copy, Default)]
struct ViewEdge {
    /// Buckets ending at or below this price hold no bid still in view.
    bid_floor: Option<Decimal>,
    /// Buckets starting above this price hold no ask still in view.
    ask_ceiling: Option<Decimal>,
    grouping: Decimal,
}

impl ViewEdge {
    fn of(book: &OrderBook, previous_levels: (usize, usize), grouping: Decimal) -> Self {
        if !matches!(book.coverage(), Some(BookCoverage::Window { .. })) {
            return Self::default();
        }
        let (bids, asks) = (book.bids(), book.asks());
        Self {
            bid_floor: (bids.len() >= previous_levels.0)
                .then(|| bids.keys().next().copied())
                .flatten(),
            ask_ceiling: (asks.len() >= previous_levels.1)
                .then(|| asks.keys().next_back().copied())
                .flatten(),
            grouping,
        }
    }

    /// Whether every price of the bucket at `key` lies past the view's end.
    fn is_past(self, (side, bucket): LevelKey) -> bool {
        match side {
            SideKey::Bid => self
                .bid_floor
                .is_some_and(|floor| bucket + self.grouping <= floor),
            SideKey::Ask => self.ask_ceiling.is_some_and(|ceiling| bucket > ceiling),
        }
    }
}

fn aggregate_book(book: &OrderBook, grouping: Decimal) -> BTreeMap<LevelKey, Decimal> {
    let mut grouped = BTreeMap::new();
    for (&price, &quantity) in book.bids() {
        add_bucket(&mut grouped, SideKey::Bid, price, quantity, grouping);
    }
    for (&price, &quantity) in book.asks() {
        add_bucket(&mut grouped, SideKey::Ask, price, quantity, grouping);
    }
    grouped
}

fn add_bucket(
    grouped: &mut BTreeMap<LevelKey, Decimal>,
    side: SideKey,
    price: Decimal,
    quantity: Decimal,
    grouping: Decimal,
) {
    *grouped
        .entry((side, bucket_of(price, grouping)))
        .or_insert(Decimal::ZERO) += quantity;
}

/// The bucket `price` aggregates into: the one rule both reconcile paths share.
fn bucket_of(price: Decimal, grouping: Decimal) -> Decimal {
    (price / grouping).trunc() * grouping
}

/// The total resting in one bucket, read off the book alone, with the key as
/// a full pass would spell it (its lowest level's); `None` when the bucket is empty.
///
/// The scan reaches one bucket past each bound and keeps only the levels
/// [`bucket_of`] puts in the bucket, so a quotient rounded across a bucket
/// boundary is summed exactly where `aggregate_book` sums it.
fn bucket_total(
    book: &OrderBook,
    (side, bucket): LevelKey,
    grouping: Decimal,
) -> Option<(Decimal, Decimal)> {
    let levels = match side {
        SideKey::Bid => book.bids(),
        SideKey::Ask => book.asks(),
    };
    let low = bucket.saturating_sub(grouping);
    let high = bucket.saturating_add(grouping).saturating_add(grouping);
    let mut total: Option<(Decimal, Decimal)> = None;
    for (&price, &quantity) in levels.range(low..high) {
        let level_bucket = bucket_of(price, grouping);
        if level_bucket == bucket {
            total.get_or_insert((level_bucket, Decimal::ZERO)).1 += quantity;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_orderbook::{BookCoverage, BookLevel};
    use std::str::FromStr as _;

    fn dec(value: &str) -> Decimal {
        Decimal::from_str(value).unwrap()
    }

    fn level(price: &str, quantity: &str) -> BookLevel {
        BookLevel::new(dec(price), dec(quantity)).unwrap()
    }

    fn snapshot(update_id: u64) -> BookSnapshot {
        BookSnapshot::new(
            update_id,
            vec![level("99", "2"), level("100", "3")],
            vec![level("101", "4"), level("102", "5")],
            BookCoverage::Full,
        )
    }

    fn enabled_config() -> HeatmapConfig {
        HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            ..HeatmapConfig::default()
        }
    }

    fn trade(id: u64, timestamp_ms: i64, side: Side) -> Trade {
        Trade {
            agg_id: id,
            timestamp_ms,
            price: dec("101"),
            quantity: dec("2"),
            side,
        }
    }

    #[test]
    fn coverage_and_runs_begin_only_when_snapshot_syncs() {
        let mut history = LiquidityHistory::new(enabled_config());
        assert_eq!(history.status(), HistoryStatus::Empty);
        assert_eq!(history.runs().count(), 0);
        assert_eq!(history.coverage_segments().count(), 0);

        let delta = BookDelta::new(1, 1, vec![], vec![]);
        assert!(matches!(
            history.apply_delta(90, &delta),
            Err(HistoryError::NotSynchronized)
        ));
        assert_eq!(history.coverage_segments().count(), 0);

        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        assert_eq!(
            history.status(),
            HistoryStatus::Synced {
                generation: 1,
                last_update_id: Some(10),
                last_event_ms: 100,
            }
        );
        assert_eq!(
            history.coverage_segments().collect::<Vec<_>>(),
            [&CoverageSegment {
                generation: 1,
                start_ms: 100,
                end_ms: None,
            }]
        );
        assert_eq!(history.active_level_count(), 4);
        assert!(history.runs().all(|run| run.start_ms == 100));
    }

    #[test]
    fn bucket_total_is_rle_encoded_not_individual_level_churn() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        history
            .install_snapshot(
                100,
                1,
                BookSnapshot::new(
                    10,
                    vec![level("100.1", "2"), level("100.9", "3")],
                    vec![level("102", "1")],
                    BookCoverage::Full,
                ),
            )
            .unwrap();
        let initial_bid = history
            .runs()
            .find(|run| run.side == BookSide::Bid)
            .unwrap();
        assert_eq!(initial_bid.price_bucket, dec("100"));
        assert_eq!(initial_bid.quantity, dec("5"));

        // Both exchange levels change, but their bucket sum remains five.
        history
            .apply_delta(
                110,
                &BookDelta::new(
                    11,
                    11,
                    vec![level("100.1", "4"), level("100.9", "1")],
                    vec![],
                ),
            )
            .unwrap();
        assert_eq!(history.archived_run_count(), 0);
        let unchanged = history
            .runs()
            .find(|run| run.side == BookSide::Bid)
            .unwrap();
        assert_eq!(unchanged.start_ms, 100);
        assert_eq!(unchanged.quantity, dec("5"));

        history
            .apply_delta(
                120,
                &BookDelta::new(12, 12, vec![level("100.9", "2")], vec![]),
            )
            .unwrap();
        let bid_runs: Vec<_> = history
            .runs()
            .filter(|run| run.side == BookSide::Bid)
            .collect();
        assert_eq!(bid_runs.len(), 2);
        assert!(bid_runs.iter().any(|run| {
            run.quantity == dec("5") && run.start_ms == 100 && run.end_ms == Some(120)
        }));
        assert!(bid_runs.iter().any(|run| {
            run.quantity == dec("6") && run.start_ms == 120 && run.end_ms.is_none()
        }));
    }

    #[test]
    fn small_quantity_churn_merges_into_one_band() {
        let mut history = LiquidityHistory::new(enabled_config());
        history
            .install_snapshot(
                100,
                1,
                BookSnapshot::new(
                    10,
                    vec![level("100", "100")],
                    vec![level("101", "50")],
                    BookCoverage::Full,
                ),
            )
            .unwrap();
        let before = history.archived_run_count();
        // A +5% wiggle on the bid stays a single band (no new run).
        history
            .apply_delta(
                110,
                &BookDelta::new(11, 11, vec![level("100", "105")], vec![]),
            )
            .unwrap();
        assert_eq!(
            history.archived_run_count(),
            before,
            "small churn must not split"
        );
        // A big move from the open run's value does split.
        history
            .apply_delta(
                120,
                &BookDelta::new(12, 12, vec![level("100", "130")], vec![]),
            )
            .unwrap();
        assert!(
            history.archived_run_count() > before,
            "a real change must split"
        );
    }

    #[test]
    fn indexed_run_query_matches_full_intersection_filter() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        history
            .apply_delta(120, &BookDelta::new(11, 11, vec![level("99", "7")], vec![]))
            .unwrap();
        history
            .apply_delta(
                130,
                &BookDelta::new(12, 12, vec![], vec![level("101", "8")]),
            )
            .unwrap();

        let start_ms = 121;
        let end_ms = 131;
        let latest_ms = history.latest_book_ms().unwrap();
        let expected: Vec<_> = history
            .runs()
            .filter(|run| run.start_ms < end_ms && run.end_ms.unwrap_or(latest_ms) > start_ms)
            .cloned()
            .collect();
        let indexed: Vec<_> = history
            .runs_intersecting(start_ms, end_ms)
            .cloned()
            .collect();
        assert_eq!(indexed, expected);
    }

    #[test]
    fn resync_closes_generation_and_preserves_explicit_gap() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        history.mark_gap(150, "sequence_gap").unwrap();

        assert!(matches!(
            history.status(),
            HistoryStatus::Gap {
                from_generation: Some(1),
                start_ms: 150,
                ..
            }
        ));
        assert_eq!(history.active_level_count(), 0);
        assert!(!history.book().is_initialized());

        history.install_snapshot(200, 2, snapshot(50)).unwrap();
        let segments: Vec<_> = history.coverage_segments().cloned().collect();
        assert_eq!(
            segments,
            [
                CoverageSegment {
                    generation: 1,
                    start_ms: 100,
                    end_ms: Some(150),
                },
                CoverageSegment {
                    generation: 2,
                    start_ms: 200,
                    end_ms: None,
                },
            ]
        );
        let gaps: Vec<_> = history.coverage_gaps().cloned().collect();
        assert_eq!(
            gaps,
            [CoverageGap {
                from_generation: Some(1),
                to_generation: Some(2),
                start_ms: 150,
                end_ms: Some(200),
                reason: "sequence_gap".to_owned(),
            }]
        );
        assert!(
            history
                .runs()
                .filter(|run| run.generation == 1)
                .all(|run| run.end_ms == Some(150))
        );
        assert!(
            history
                .runs()
                .filter(|run| run.generation == 2)
                .all(|run| run.start_ms == 200)
        );
    }

    #[test]
    fn rejected_delta_opens_gap_and_requires_new_snapshot() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        let error = history
            .apply_delta(
                120,
                &BookDelta::new(12, 12, vec![level("100", "9")], vec![]),
            )
            .unwrap_err();
        assert!(matches!(
            error,
            HistoryError::Book(BookError::SequenceGap { .. })
        ));
        assert!(matches!(history.status(), HistoryStatus::Gap { .. }));
        assert!(matches!(
            history.apply_delta(130, &BookDelta::new(13, 13, vec![], vec![])),
            Err(HistoryError::NotSynchronized)
        ));
    }

    #[test]
    fn retention_clips_runs_and_coverage_to_the_honest_window() {
        let config = HeatmapConfig {
            enabled: true,
            retention_ms: 1_000,
            price_grouping: Decimal::ONE,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        history.install_snapshot(0, 1, snapshot(10)).unwrap();
        history
            .apply_delta(
                500,
                &BookDelta::new(11, 11, vec![level("100", "7")], vec![]),
            )
            .unwrap();
        history
            .apply_delta(
                1_500,
                &BookDelta::new(12, 12, vec![level("100", "8")], vec![]),
            )
            .unwrap();

        assert!(history.runs().all(|run| run.start_ms >= 500));
        assert_eq!(history.coverage_segments().next().unwrap().start_ms, 500);
        assert!(history.counters().runs_evicted > 0);
    }

    #[test]
    fn run_and_aggression_caps_evict_oldest_records() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            max_history_runs: 1,
            max_aggressions: 2,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        for (id, timestamp, quantity) in [(11, 110, "6"), (12, 120, "7"), (13, 130, "8")] {
            history
                .apply_delta(
                    timestamp,
                    &BookDelta::new(id, id, vec![level("100", quantity)], vec![]),
                )
                .unwrap();
        }
        assert!(history.archived_run_count() <= 1);
        assert!(history.counters().runs_evicted > 0);

        history.record_aggression(&trade(1, 131, Side::Buy));
        history.record_aggression(&trade(2, 132, Side::Sell));
        history.record_aggression(&trade(3, 133, Side::Buy));
        assert_eq!(
            history
                .aggressions()
                .map(|aggression| aggression.agg_id)
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(history.counters().aggressions_evicted, 1);
    }

    /// Retention bounds what the chart draws, never what a quantity means:
    /// evicting the session's biggest print must not move the size scale, or
    /// every bubble would quietly inflate as the big prints age out.
    #[test]
    fn evicting_a_print_never_moves_the_bubble_scale() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            max_aggressions: 1,
            bubble_cluster_ms: 0,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        history.record_aggression(&Trade {
            agg_id: 1,
            timestamp_ms: 100,
            price: dec("101"),
            quantity: dec("50"),
            side: Side::Buy,
        });
        let anchored = history.bubble_size_reference();
        assert_eq!(anchored, dec("50"));

        // The cap evicts the big print; the scale still remembers it.
        history.record_aggression(&trade(2, 200, Side::Sell));
        assert_eq!(history.aggressions().count(), 1);
        assert_eq!(history.counters().aggressions_evicted, 1);
        assert_eq!(history.bubble_size_reference(), anchored);
    }

    /// The count cap leaves the protected prints and still evicts older ones;
    /// the byte cap bounds even protected ones.
    #[test]
    fn the_count_cap_leaves_protected_prints() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            max_aggressions: 2,
            bubble_cluster_ms: 0,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config.clone());
        history.protect_prints_from(Some(200));
        for (agg_id, timestamp_ms) in [(1, 100), (2, 150), (3, 200), (4, 250), (5, 300)] {
            history.record_aggression(&trade(agg_id, timestamp_ms, Side::Buy));
        }
        let kept: Vec<i64> = history
            .aggressions()
            .map(|print| print.timestamp_ms)
            .collect();
        assert_eq!(
            kept,
            [200, 250, 300],
            "the cap stops at the protected print"
        );
        assert_eq!(history.evicted_through_ms(), Some(150));

        let mut bounded = LiquidityHistory::new(HeatmapConfig {
            max_history_bytes: 1_024,
            ..config
        });
        bounded.protect_prints_from(Some(0));
        for agg_id in 1..=200 {
            bounded.record_aggression(&trade(agg_id, i64::try_from(agg_id).unwrap(), Side::Buy));
        }
        assert!(
            bounded.approximate_history_bytes() <= 1_024,
            "the byte cap still holds"
        );
    }

    /// Changing the clustering window changes what "one cluster" means, so
    /// the scale rebuilds from the retained prints — and a structural
    /// grouping reset starts it over with the history it just cleared.
    #[test]
    fn cluster_window_changes_rebuild_the_bubble_scale_from_retained_prints() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            bubble_cluster_ms: 0,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config.clone());
        // Two raw prints on one level, 500ms apart: separate clusters raw,
        // one cluster of 4 once the window covers them.
        history.record_aggression(&trade(1, 100, Side::Buy));
        history.record_aggression(&trade(2, 600, Side::Buy));
        assert_eq!(history.bubble_size_reference(), dec("2"));

        history
            .update_config(HeatmapConfig {
                bubble_cluster_ms: 1_000,
                ..config
            })
            .unwrap();
        assert_eq!(history.bubble_size_reference(), dec("4"));

        // A grouping reset drops the prints, and the scale with them.
        history.reset_price_grouping(dec("2")).unwrap();
        assert_eq!(history.bubble_size_reference(), Decimal::ZERO);
    }

    #[test]
    fn approximate_byte_budget_truncates_oldest_complete_history() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            max_history_bytes: 1_024,
            max_history_runs: 10_000,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        history.install_snapshot(100, 1, snapshot(10)).unwrap();

        for step in 1_u64..=20 {
            let quantity = Decimal::from(step + 10);
            history
                .apply_delta(
                    100 + step as i64,
                    &BookDelta::new(
                        10 + step,
                        10 + step,
                        vec![
                            BookLevel::new(dec("99"), quantity).unwrap(),
                            BookLevel::new(dec("100"), quantity).unwrap(),
                        ],
                        vec![
                            BookLevel::new(dec("101"), quantity).unwrap(),
                            BookLevel::new(dec("102"), quantity).unwrap(),
                        ],
                    ),
                )
                .unwrap();
        }

        assert!(history.approximate_history_bytes() <= 1_024);
        assert!(history.counters().runs_evicted > 0);
        let coverage_start = history.coverage_segments().next().unwrap().start_ms;
        assert!(
            history.runs().all(|run| run.start_ms >= coverage_start),
            "coverage may not claim history older than retained runs"
        );
    }

    #[test]
    fn aggression_mapping_never_mutates_the_order_book() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        let before = history.book().clone();

        history.record_aggression(&trade(1, 101, Side::Buy));
        history.record_aggression(&trade(2, 102, Side::Sell));

        assert_eq!(history.book(), &before);
        let aggressions: Vec<_> = history.aggressions().collect();
        assert_eq!(aggressions[0].side, Side::Buy);
        assert_eq!(aggressions[1].side, Side::Sell);
    }

    #[test]
    fn grouping_change_requires_explicit_reset() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();

        let requested = HeatmapConfig {
            price_grouping: dec("0.5"),
            ..history.config().clone()
        };
        assert!(matches!(
            history.update_config(requested),
            Err(HistoryError::PriceGroupingResetRequired {
                current,
                requested
            }) if current == Decimal::ONE && requested == dec("0.5")
        ));
        assert!(history.book().is_initialized());

        let reset = history.reset_price_grouping(dec("0.5")).unwrap();
        assert_eq!(reset.previous, Decimal::ONE);
        assert_eq!(reset.current, dec("0.5"));
        assert!(reset.dropped_runs > 0);
        assert_eq!(history.status(), HistoryStatus::Empty);
        assert_eq!(history.runs().count(), 0);
        assert!(!history.book().is_initialized());
    }

    #[test]
    fn visual_aggression_toggle_preserves_bounded_factual_history() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.record_aggression(&trade(1, 100, Side::Buy));
        history.record_aggression(&trade(2, 101, Side::Buy));
        assert_eq!(history.aggressions().count(), 2);

        let config = HeatmapConfig {
            show_aggressions: false,
            max_aggressions: 1,
            ..history.config().clone()
        };
        history.update_config(config).unwrap();
        assert_eq!(history.aggressions().count(), 1);
        assert_eq!(history.aggressions().next().unwrap().agg_id, 2);
        history.record_aggression(&trade(3, 102, Side::Sell));
        assert_eq!(history.aggressions().count(), 1);
        assert_eq!(history.aggressions().next().unwrap().agg_id, 3);
    }

    #[test]
    fn stale_delta_does_not_split_runs() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        let runs_before = history.runs().count();
        let outcome = history
            .apply_delta(
                110,
                &BookDelta::new(9, 10, vec![level("100", "999")], vec![]),
            )
            .unwrap();
        assert!(matches!(outcome, ApplyOutcome::Stale { .. }));
        assert_eq!(history.runs().count(), runs_before);
        assert_eq!(history.counters().deltas_stale, 1);
    }

    #[test]
    fn rejects_backwards_book_time_and_reused_generation() {
        let mut history = LiquidityHistory::new(enabled_config());
        history.install_snapshot(100, 1, snapshot(10)).unwrap();
        assert!(matches!(
            history.mark_gap(99, "late"),
            Err(HistoryError::BackwardsTimestamp {
                last_ms: 100,
                got_ms: 99
            })
        ));
        history.mark_gap(110, "resync").unwrap();
        assert!(matches!(
            history.install_snapshot(120, 1, snapshot(20)),
            Err(HistoryError::GenerationNotAdvanced {
                previous: 1,
                got: 1
            })
        ));
    }
    /// A feed that streams prints and no book still knows what time it is.
    ///
    /// The chart's live edge — the instant the tape's right edge stands for —
    /// used to be read off `latest_book_ms`, and only a depth snapshot or
    /// delta ever writes that. MetaTrader without market depth and every
    /// recorded replay therefore reported no live edge, so they had no tape at
    /// all: the chip said "on" and the canvas stayed empty. The tape is drawn
    /// from prints, so prints are what anchor it.
    #[test]
    fn a_print_moves_the_clock_with_no_book_at_all() {
        let mut history = LiquidityHistory::new(HeatmapConfig {
            enabled: false,
            show_aggressions: true,
            ..HeatmapConfig::default()
        });
        assert_eq!(history.latest_ms(), None, "nothing has arrived yet");

        history.record_aggression(&Trade {
            agg_id: 1,
            timestamp_ms: 1_700,
            price: Decimal::from(100),
            quantity: Decimal::from(3),
            side: Side::Buy,
        });
        assert_eq!(
            history.latest_book_ms(),
            None,
            "no book was captured, and none is claimed"
        );
        assert_eq!(
            history.latest_print_ms(),
            Some(1_700),
            "the tape has its own clock"
        );
        assert_eq!(
            history.latest_ms(),
            Some(1_700),
            "and the chart's now comes from whichever stream is running"
        );

        // An older print never rewinds the edge.
        history.record_aggression(&Trade {
            agg_id: 2,
            timestamp_ms: 1_200,
            price: Decimal::from(100),
            quantity: Decimal::from(1),
            side: Side::Sell,
        });
        assert_eq!(
            history.latest_ms(),
            Some(1_700),
            "the edge only moves forward"
        );
    }

    /// The distance between the two clocks is exactly the gap the trader sees
    /// between the newest bubble and the tape's right edge.
    ///
    /// It is worth a number of its own because the chart cannot show it any
    /// other way: the depth map is drawn out to the book's clock and the
    /// bubbles to the print clock, so the two halves of one frame end in
    /// different places and nothing on the canvas says by how much. Past the
    /// lane's own window the bubbles stop being drawn on the tape altogether,
    /// which reads as "no aggression happened" — the one thing it never means.
    #[test]
    fn the_gap_between_the_two_clocks_is_reported_as_a_number() {
        let config = HeatmapConfig {
            enabled: true,
            price_grouping: Decimal::ONE,
            show_aggressions: true,
            ..HeatmapConfig::default()
        };
        let mut history = LiquidityHistory::new(config);
        assert_eq!(
            history.tape_age(),
            None,
            "no clock has moved: there is nothing to report"
        );

        history.install_snapshot(10_000, 1, snapshot(10)).unwrap();
        assert_eq!(
            history.tape_age(),
            None,
            "one book instant is the zero, not yet an observation window"
        );
        // The book carries on with nothing printing: the tape has no mark to
        // be late, and the only honest measure is how long it has watched.
        // Every restart and every symbol switch enters this state, so a chart
        // opened into a lull would otherwise sit empty and say nothing.
        history
            .apply_delta(
                14_000,
                &BookDelta::new(11, 11, vec![level("100", "7")], vec![]),
            )
            .unwrap();
        assert_eq!(history.tape_age(), Some(TapeAge::NothingYet(4_000)));

        // A print from four seconds before the book's instant: the bubble is
        // drawn four seconds left of an edge the book put where it is.
        history.record_aggression(&Trade {
            agg_id: 1,
            timestamp_ms: 6_000,
            price: Decimal::from(100),
            quantity: Decimal::from(2),
            side: Side::Buy,
        });
        assert_eq!(history.tape_age(), Some(TapeAge::Behind(8_000)));

        // The tape catches up: the two clocks agree and there is nothing to
        // declare. Reported as absent rather than as zero, so a caller cannot
        // print "0 s behind" at a tape that is perfectly current.
        history.record_aggression(&Trade {
            agg_id: 2,
            timestamp_ms: 14_000,
            price: Decimal::from(100),
            quantity: Decimal::from(2),
            side: Side::Buy,
        });
        assert_eq!(history.tape_age(), None);

        // And a tape running ahead of the book is not a late tape either —
        // the lane's edge follows whichever clock is newer, so the newest
        // bubble is sitting on it.
        history.record_aggression(&Trade {
            agg_id: 3,
            timestamp_ms: 16_000,
            price: Decimal::from(100),
            quantity: Decimal::from(2),
            side: Side::Buy,
        });
        assert_eq!(history.tape_age(), None);
    }

    /// The live projection cuts the tape at the live seam every frame. Prints
    /// arrive in time order on every venue this app reads, so the cut starts
    /// at the seam instead of walking every retained print — the walk that
    /// grew with the session until the 100,000-print cap bound it.
    #[test]
    fn a_cut_in_time_order_starts_at_the_seam() {
        let mut history = LiquidityHistory::new(enabled_config());
        for id in 1..=10 {
            history.record_aggression(&trade(id, id as i64 * 10, Side::Buy));
        }
        let cut: Vec<u64> = history.aggressions_since(55).map(|a| a.agg_id).collect();
        assert_eq!(cut, vec![6, 7, 8, 9, 10]);
        assert_eq!(history.aggressions_since(i64::MIN).count(), 10);
        assert_eq!(history.aggressions_since(1_000).count(), 0);
        assert_eq!(history.aggression_count(), 10);
    }

    /// The retained tape is only *almost* in time order: a print can arrive
    /// older than the one before it. Such a print must never hide one the cut
    /// owns, and must not turn the seam cut off for as long as it is retained
    /// — up to a whole retention window.
    #[test]
    fn a_late_print_neither_hides_a_print_from_the_cut_nor_turns_it_off() {
        let mut history = LiquidityHistory::new(HeatmapConfig {
            max_aggressions: 6,
            ..enabled_config()
        });
        let owned = |history: &LiquidityHistory, from: i64| -> Vec<u64> {
            let mut ids: Vec<u64> = history
                .aggressions_since(from)
                .filter(|a| a.timestamp_ms >= from)
                .map(|a| a.agg_id)
                .collect();
            ids.sort_unstable();
            ids
        };
        let every = |history: &LiquidityHistory, from: i64| -> Vec<u64> {
            let mut ids: Vec<u64> = history
                .aggressions()
                .filter(|a| a.timestamp_ms >= from)
                .map(|a| a.agg_id)
                .collect();
            ids.sort_unstable();
            ids
        };
        for (id, at) in [(1, 10), (2, 30), (3, 20), (4, 40), (5, 50), (6, 60)] {
            history.record_aggression(&trade(id, at, Side::Sell));
        }
        for from in [0, 15, 20, 25, 30, 35, 55, 61] {
            assert_eq!(
                owned(&history, from),
                every(&history, from),
                "cut at {from}"
            );
        }
        assert_eq!(
            history.aggressions_since(55).count(),
            1,
            "the late print (3 at 20) does not make a cut at 55 walk the tape"
        );

        // A late print at the newest end, then the cap evicts from the front.
        history.record_aggression(&trade(7, 15, Side::Buy));
        for from in [0, 15, 16, 55, 61] {
            assert_eq!(
                owned(&history, from),
                every(&history, from),
                "cut at {from}"
            );
        }
        assert!(history.aggressions_since(55).count() <= 2);
    }

    /// Levels a side the fixture's ladder shows, one tick apart: MetaTrader's
    /// DOM, differed into a snapshot and deltas as the bridge's is.
    const LADDER: i64 = 10;

    fn ladder(best_bid: i64) -> (Vec<BookLevel>, Vec<BookLevel>) {
        let rung = |price: i64| level(&price.to_string(), "7");
        (
            (0..LADDER).map(|k| rung(best_bid - k)).collect(),
            (0..LADDER).map(|k| rung(best_bid + 1 + k)).collect(),
        )
    }

    /// Feed `images` through the differ a full-image venue is read with.
    fn observe_images(
        coverage: BookCoverage,
        images: &[(i64, Vec<BookLevel>, Vec<BookLevel>)],
    ) -> LiquidityHistory {
        use quantick_orderbook::{ImageOutcome, SnapshotDiffer};
        let mut differ = SnapshotDiffer::new(coverage);
        let mut history = LiquidityHistory::new(enabled_config());
        for (at_ms, bids, asks) in images {
            match differ.observe(bids, asks) {
                ImageOutcome::Snapshot(snapshot) => {
                    history.install_snapshot(*at_ms, 1, snapshot).unwrap();
                }
                ImageOutcome::Delta(delta) => {
                    history.apply_delta(*at_ms, &delta).unwrap();
                }
                ImageOutcome::Unchanged => {}
                ImageOutcome::Crossed { .. } => panic!("the fixture never crosses"),
            }
        }
        history
    }

    /// The reductions a native-row projection would turn into marks.
    fn drawn_reductions(history: &LiquidityHistory) -> Vec<(BookSide, Decimal, bool)> {
        use crate::config::DisplayGrouping;
        use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, dec("100"));
        let grouped = sweep_grouped_runs(
            history.runs(),
            history.coverage_segments(),
            grouping,
            GroupingWindow {
                start_ms: 0,
                end_ms: 10_000,
                open_run_end_ms: history.latest_book_ms().unwrap(),
                price_low: dec("0"),
                price_high: dec("1000"),
            },
        );
        crate::interaction::liquidity_events(&grouped.transitions)
            .into_iter()
            .map(|event| (event.side, event.price_bucket, event.full_removal))
            .collect()
    }

    fn window() -> BookCoverage {
        BookCoverage::Window {
            levels_per_side: LADDER as usize,
        }
    }

    #[test]
    fn a_level_sliding_off_a_depth_window_is_not_a_reduction() {
        // The price climbs three ticks. Each step the ladder gains a bid at
        // the top and stops showing its lowest one; the asks lose their best
        // (lifted) and show one more at the far end.
        let images: Vec<_> = (0..4)
            .map(|step| {
                let (bids, asks) = ladder(500 + step);
                (100 + step * 100, bids, asks)
            })
            .collect();
        let history = observe_images(window(), &images);

        let left: Vec<_> = history
            .runs()
            .filter(|run| run.left_view)
            .map(|run| (run.side, run.price_bucket, run.end_ms))
            .collect();
        assert_eq!(
            left,
            [
                (BookSide::Bid, dec("491"), Some(200)),
                (BookSide::Bid, dec("492"), Some(300)),
                (BookSide::Bid, dec("493"), Some(400)),
            ],
            "the three bids that slid off the far end, and nothing else"
        );
        assert_eq!(
            drawn_reductions(&history),
            [
                (BookSide::Ask, dec("501"), true),
                (BookSide::Ask, dec("502"), true),
                (BookSide::Ask, dec("503"), true),
            ],
            "only the asks the price went through are reductions"
        );
    }

    #[test]
    fn a_jump_takes_every_level_it_leaves_behind_out_of_view() {
        let (bids, asks) = ladder(500);
        let (jumped_bids, jumped_asks) = ladder(506);
        let history = observe_images(
            window(),
            &[(100, bids, asks), (200, jumped_bids, jumped_asks)],
        );
        let left = history.runs().filter(|run| run.left_view).count();
        assert_eq!(left, 6, "bids 491..=496 left the ten-level view");
        let reductions = drawn_reductions(&history);
        assert!(
            reductions.iter().all(|(side, _, _)| *side == BookSide::Ask),
            "no bid was reported gone: {reductions:?}"
        );
    }

    #[test]
    fn a_pull_at_the_far_edge_of_a_depth_window_stays_a_reduction() {
        // The outermost bid is cancelled. The ladder then shows the next
        // level out, so the far edge moves away from the price, not towards.
        let (bids, asks) = ladder(500);
        let mut pulled = bids.clone();
        pulled.pop();
        pulled.push(level("490", "7"));
        let history = observe_images(window(), &[(100, bids, asks.clone()), (200, pulled, asks)]);
        assert!(history.runs().all(|run| !run.left_view));
        assert_eq!(
            drawn_reductions(&history),
            [(BookSide::Bid, dec("491"), true)]
        );
    }

    #[test]
    fn a_pull_from_a_ladder_with_room_stays_a_reduction() {
        // Nine bids remain: the view was not what removed the tenth.
        let (bids, asks) = ladder(500);
        let mut thinner = bids.clone();
        thinner.pop();
        let history = observe_images(window(), &[(100, bids, asks.clone()), (200, thinner, asks)]);
        assert!(history.runs().all(|run| !run.left_view));
        assert_eq!(
            drawn_reductions(&history),
            [(BookSide::Bid, dec("491"), true)]
        );
    }

    #[test]
    fn a_diff_stream_reports_its_far_edge_removals() {
        // Binance's book is a starting image plus the exchange's own updates:
        // a level it zeroes was reported gone, wherever it sits.
        let images: Vec<_> = (0..2)
            .map(|step| {
                let (bids, asks) = ladder(500 + step);
                (100 + step * 100, bids, asks)
            })
            .collect();
        let history = observe_images(
            BookCoverage::Limited {
                levels_per_side: LADDER as usize,
            },
            &images,
        );
        assert!(history.runs().all(|run| !run.left_view));
        assert_eq!(
            drawn_reductions(&history),
            [
                (BookSide::Bid, dec("491"), true),
                (BookSide::Ask, dec("501"), true),
            ]
        );
    }
}
