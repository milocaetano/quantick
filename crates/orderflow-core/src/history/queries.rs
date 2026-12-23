//! Read-only queries over the history: status, clocks, runs, aggressions and coverage.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
    #[must_use]
    pub fn config(&self) -> &C {
        &self.config
    }

    /// The capture half of [`Self::config`]: what this history reads.
    #[must_use]
    pub fn capture(&self) -> &CaptureConfig {
        &self.capture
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

    /// Advances on every event that replaces what the history held instead
    /// of extending it: a snapshot installed, a gap opened, the capture
    /// bucket reset or resized. A cache built under another epoch read a
    /// history this one no longer is. Retention and the caps cut history
    /// too, but on nearly every update under retention, so they are not an
    /// epoch: a cache that reads a cut keys the cut itself
    /// ([`Self::truncated_through_ms`], [`Self::book_eviction`]).
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// This history as the successor of one at epoch `previous`, so a cache
    /// that outlives the history it read never matches this one.
    #[must_use]
    pub fn succeeding(mut self, previous: u64) -> Self {
        self.epoch = previous.wrapping_add(1);
        self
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

    /// The oldest print time the count cap leaves
    /// ([`Self::protect_prints_from`]); `None` while it leaves none.
    #[must_use]
    pub fn protected_from_ms(&self) -> Option<i64> {
        self.protected_from_ms
    }

    /// The latest end among the closed runs retention or a cap evicted:
    /// the history after it is whole. `None` until the first eviction.
    #[must_use]
    pub fn runs_evicted_through_ms(&self) -> Option<i64> {
        self.runs_evicted_through_ms
    }

    /// The latest cutoff retention or a cap truncated the book at, before
    /// any book too: every run still standing then begins there at the
    /// earliest, and every instant up to it reads one heat scale. `None`
    /// before the first record, and after a grouping reset.
    #[must_use]
    pub fn truncated_through_ms(&self) -> Option<i64> {
        self.truncated_through_ms
    }

    /// Where the recorded book began and where what is kept of it begins,
    /// once retention or a cap has evicted part of it: the book between the
    /// two was recorded and is gone, never an empty book. `None` until the
    /// first eviction.
    #[must_use]
    pub fn book_eviction(&self) -> Option<BookEviction> {
        self.book_eviction
    }

    /// The book held now; `None` before any was recorded.
    #[must_use]
    pub fn book_held(&self) -> Option<BookHeld> {
        let from_ms = self.coverage.front()?.start_ms;
        let limit = match self.book_eviction {
            None => HeldLimit::Start,
            Some(cut) if self.retention_start_ms() >= Some(cut.retained_from_ms) => {
                HeldLimit::Retention
            }
            Some(_) => HeldLimit::Memory,
        };
        Some(BookHeld {
            span_ms: self.latest_book_ms?.saturating_sub(from_ms),
            limit,
        })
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
            .map(|latest| latest.saturating_sub(self.capture.retention_ms))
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

    /// Approximate bytes used by the bounded event history — the display
    /// side and the exact level log's closed records, held together under
    /// [`CaptureConfig::max_history_bytes`]
    /// ([`CaptureConfig::history_byte_split`]).
    #[must_use]
    pub fn approximate_history_bytes(&self) -> usize {
        self.display_history_bytes() + self.exact.bytes()
    }

    /// The display side of [`Self::approximate_history_bytes`]: closed display
    /// runs and aggressions, plus the session scales, the one accumulation
    /// retention does *not* bound.
    pub(super) fn display_history_bytes(&self) -> usize {
        self.archived.bytes()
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
    pub fn runs(&self) -> impl Iterator<Item = LiquidityRun> {
        (self.archived.since(0)).chain(self.active.values().copied())
    }

    /// The runs finalized after the first `closed` this history finalized
    /// ([`HistoryCounters::runs_closed`]), oldest first; `None` when one of
    /// them is already evicted, so a reader that folds runs once refolds.
    #[must_use]
    pub fn runs_closed_since(&self, closed: u64) -> Option<impl Iterator<Item = LiquidityRun>> {
        let new = usize::try_from(self.counters.runs_closed.checked_sub(closed)?).ok()?;
        let from = self.archived.len().checked_sub(new)?;
        Some(self.archived.since(from))
    }

    /// The runs still open: one per side and bucket of the current book.
    pub fn open_runs(&self) -> impl Iterator<Item = LiquidityRun> {
        self.active.values().copied()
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
    ) -> impl Iterator<Item = LiquidityRun> {
        self.intersecting(&self.archived, &self.active, start_ms, end_ms)
    }

    /// [`Self::runs_intersecting`] over the exact level log: one record per
    /// total a bucket held, so consecutive records are an update's true before
    /// and after.
    pub(crate) fn exact_runs_intersecting(
        &self,
        start_ms: i64,
        end_ms: i64,
    ) -> impl Iterator<Item = LiquidityRun> {
        self.intersecting(&self.exact.archived, &self.exact.active, start_ms, end_ms)
    }

    /// The exact level log's closed records, oldest first, then its open ones.
    #[cfg(test)]
    pub(crate) fn exact_runs(&self) -> impl Iterator<Item = LiquidityRun> {
        (self.exact.archived.since(0)).chain(self.exact.active.values().copied())
    }

    /// Approximate bytes of the exact level log's closed records, held under
    /// its share of [`CaptureConfig::max_history_bytes`].
    #[cfg(test)]
    #[must_use]
    pub(crate) fn exact_log_bytes(&self) -> usize {
        self.exact.bytes()
    }

    /// The latest end among the exact records retention or a cap evicted: a
    /// reduction at or before it may have lost its before.
    #[must_use]
    pub(crate) fn exact_evicted_through_ms(&self) -> Option<i64> {
        self.exact.evicted_through_ms()
    }

    fn intersecting<'a>(
        &'a self,
        archived: &'a ClosedRuns,
        active: &'a BTreeMap<LevelKey, LiquidityRun>,
        start_ms: i64,
        end_ms: i64,
    ) -> impl Iterator<Item = LiquidityRun> {
        let effective_start = self
            .retention_start_ms()
            .map_or(start_ms, |retained| start_ms.max(retained));
        let latest_ms = self.latest_book_ms.unwrap_or(end_ms);
        let valid_window = end_ms > effective_start;
        archived
            .ended_after(effective_start)
            .chain(active.values().copied())
            .filter(move |run| {
                let run_end = run.end_ms.unwrap_or(latest_ms);
                valid_window && run.start_ms < end_ms && run_end > effective_start
            })
    }

    /// The scale a heat band that began at `time_ms` is coloured against:
    /// the one measured then, never a later one, so the book that came after
    /// cannot recolour it. The trader's pinned maximum
    /// ([`IntensityMode::Fixed`]) replaces every measured scale. `None`
    /// before any book held a size.
    #[must_use]
    pub fn heat_scale_at(&self, time_ms: i64) -> Option<HeatScale> {
        match self.capture.intensity_mode {
            IntensityMode::Fixed(maximum) => HeatScale::pinned(
                maximum,
                self.capture.gamma,
                self.capture.heat_profile.band_ranks,
            ),
            IntensityMode::BookScale => self.heat_scales.at(time_ms),
        }
    }

    /// Changes whenever [`Self::heat_scale_at`] may answer differently for
    /// an instant under the same settings: a scale step added or dropped.
    #[must_use]
    pub fn heat_scale_revision(&self) -> u64 {
        self.heat_scales.revision()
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

    /// Quantity that maps to a full-size bubble now, on the session print scale
    /// ([`Self::bubble_size_reference_at`] the newest instant).
    #[must_use]
    pub fn bubble_size_reference(&self) -> Decimal {
        self.bubble_size_reference_at(i64::MAX)
    }

    /// Quantity that maps to a full-size bubble begun at `time_ms`.
    ///
    /// The automatic modes read the session scale accumulated since the session
    /// (or last structural reset) began, ignoring viewport and retention
    /// ([`SessionScale`]), as it stood at `time_ms`: later prints never resize a
    /// bubble already drawn. `Fixed` reads the quantity the user pinned.
    #[must_use]
    pub fn bubble_size_reference_at(&self, time_ms: i64) -> Decimal {
        match self.capture.size_reference {
            BubbleSizeReference::VisibleP99 => self.scale.p99_at(time_ms),
            BubbleSizeReference::VisibleMax => self.scale.max_at(time_ms),
            BubbleSizeReference::Fixed => self.capture.fixed_size_reference,
        }
    }

    /// Quantity that maps to a full-size summary pie now
    /// ([`Self::bubble_summary_reference_at`] the newest instant).
    #[must_use]
    pub fn bubble_summary_reference(&self) -> Decimal {
        self.bubble_summary_reference_at(i64::MAX)
    }

    /// Quantity that maps to a full-size summary pie begun at `time_ms`, on the
    /// session scale of per-minute level totals (see [`SummaryScale`]) as it
    /// stood then; `Fixed` reads the pinned quantity.
    #[must_use]
    pub fn bubble_summary_reference_at(&self, time_ms: i64) -> Decimal {
        match self.capture.size_reference {
            BubbleSizeReference::VisibleP99 => self.summary_scale.p99_at(time_ms),
            BubbleSizeReference::VisibleMax => self.summary_scale.max_at(time_ms),
            BubbleSizeReference::Fixed => self.capture.fixed_size_reference,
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
}
