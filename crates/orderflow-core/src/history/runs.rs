//! Run bookkeeping: gaps, archiving, reconciling buckets against the book and pruning.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
    pub(super) fn ensure_timestamp(&self, timestamp_ms: i64) -> Result<(), HistoryError> {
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

    pub(super) fn open_gap(&mut self, timestamp_ms: i64, reason: String) {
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
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(super) fn complete_pending_gap(&mut self, timestamp_ms: i64, generation: u64) {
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
        self.exact.close_all(timestamp_ms);
    }

    pub(super) fn archive_run(&mut self, run: LiquidityRun, end_ms: i64) {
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

    pub(super) fn start_from_current_book(&mut self, timestamp_ms: i64, generation: u64) {
        debug_assert!(self.active.is_empty());
        self.side_levels = (self.book.bids().len(), self.book.asks().len());
        for (key, quantity) in aggregate_book(&self.book, self.capture.price_grouping) {
            let run = LiquidityRun {
                generation,
                side: key.0.public(),
                price_bucket: key.1,
                quantity,
                start_ms: timestamp_ms,
                end_ms: None,
                left_view: false,
            };
            self.exact.open(key, run.clone());
            self.active.insert(key, run);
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
    /// full pass archives them in. The exact log records every touched total
    /// that changed, whether or not the display run is cut.
    pub(super) fn reconcile_touched(
        &mut self,
        timestamp_ms: i64,
        generation: u64,
        delta: &BookDelta,
    ) {
        let grouping = self.capture.price_grouping;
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
            let left_view = current.is_none() && view.is_past(key);
            self.exact
                .observe(key, current, timestamp_ms, generation, left_view);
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
                run.left_view = left_view;
                self.archive_run(run, timestamp_ms);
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

    pub(super) fn prune(&mut self, now_ms: i64) {
        let cutoff = now_ms.saturating_sub(self.capture.retention_ms);
        self.truncate_before(cutoff);

        while self.archived.len() > self.capture.max_history_runs {
            let Some(end_ms) = self.archived.front().and_then(|run| run.end_ms) else {
                break;
            };
            self.truncate_before(end_ms);
        }
        while self.aggressions.len() > self.capture.max_aggressions
            && self.aggressions.front().is_some_and(|trade| {
                self.protected_from_ms
                    .is_none_or(|protected| trade.timestamp_ms < protected)
            })
        {
            self.pop_aggression_front();
        }

        // The exact log first, under its own share: the display loop below
        // then truncates both, so neither share can push out the other.
        let (display_bytes, exact_bytes) = self.capture.history_byte_split();
        self.exact.cap(self.capture.max_history_runs, exact_bytes);
        while self.display_history_bytes() > display_bytes {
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
        self.truncated_through_ms = self.truncated_through_ms.max(Some(cutoff));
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
        self.exact.truncate_before(cutoff);
        // A standing run now begins at the cutoff, while one that ended
        // keeps its start: both must read one scale, the one in force here.
        self.heat_scales.prune(cutoff);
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
pub(super) fn quantity_diverged(run_quantity: Decimal, book_quantity: Decimal) -> bool {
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
pub(super) struct ViewEdge {
    /// Buckets ending at or below this price hold no bid still in view.
    bid_floor: Option<Decimal>,
    /// Buckets starting above this price hold no ask still in view.
    ask_ceiling: Option<Decimal>,
    grouping: Decimal,
}

impl ViewEdge {
    pub(super) fn of(book: &OrderBook, previous_levels: (usize, usize), grouping: Decimal) -> Self {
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
    pub(super) fn is_past(self, (side, bucket): LevelKey) -> bool {
        match side {
            SideKey::Bid => self
                .bid_floor
                .is_some_and(|floor| bucket + self.grouping <= floor),
            SideKey::Ask => self.ask_ceiling.is_some_and(|ceiling| bucket > ceiling),
        }
    }
}

pub(super) fn aggregate_book(book: &OrderBook, grouping: Decimal) -> BTreeMap<LevelKey, Decimal> {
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
