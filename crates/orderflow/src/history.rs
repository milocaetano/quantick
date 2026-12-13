//! Honest, run-length encoded history derived from a synchronized order book.

use std::collections::{BTreeMap, VecDeque};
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

    /// The newest timestamp among the prints evicted so far — by retention, a
    /// cap or a price-grouping reset: a print at or before it may be gone, and
    /// none after it is. `None` until the first eviction.
    #[must_use]
    pub fn evicted_through_ms(&self) -> Option<i64> {
        self.evicted_through_ms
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
                self.reconcile_current_book(timestamp_ms, generation);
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
            self.archive_run(run, timestamp_ms);
        }
    }

    fn archive_run(&mut self, run: LiquidityRun, end_ms: i64) {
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

    fn reconcile_current_book(&mut self, timestamp_ms: i64, generation: u64) {
        let next = aggregate_book(&self.book, self.config.price_grouping);
        let existing: Vec<LevelKey> = self.active.keys().copied().collect();
        let view = ViewEdge::of(&self.book, self.side_levels, self.config.price_grouping);
        self.side_levels = (self.book.bids().len(), self.book.asks().len());

        for key in existing {
            let changed = next
                .get(&key)
                .is_none_or(|quantity| quantity_diverged(self.active[&key].quantity, *quantity));
            if changed {
                let Some(mut run) = self.active.remove(&key) else {
                    continue;
                };
                run.end_ms = Some(timestamp_ms);
                run.left_view = !next.contains_key(&key) && view.is_past(key);
                self.archive_run(run, timestamp_ms);
            }
        }

        for (key, quantity) in next {
            if self.active.contains_key(&key) {
                continue;
            }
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

    fn prune(&mut self, now_ms: i64) {
        let cutoff = now_ms.saturating_sub(self.config.retention_ms);
        self.truncate_before(cutoff);

        while self.archived.len() > self.config.max_history_runs {
            let Some(end_ms) = self.archived.front().and_then(|run| run.end_ms) else {
                break;
            };
            self.truncate_before(end_ms);
        }
        while self.aggressions.len() > self.config.max_aggressions {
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
        while self
            .archived
            .front()
            .and_then(|run| run.end_ms)
            .is_some_and(|end| end <= cutoff)
        {
            self.archived.pop_front();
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
    let bucket = (price / grouping).trunc() * grouping;
    *grouped.entry((side, bucket)).or_insert(Decimal::ZERO) += quantity;
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;
