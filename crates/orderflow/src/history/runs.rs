//! Run bookkeeping: gaps, archiving, reconciling buckets against the book and pruning.

use super::*;

impl LiquidityHistory {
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

    pub(super) fn start_from_current_book(&mut self, timestamp_ms: i64, generation: u64) {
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

    pub(super) fn reconcile_current_book(&mut self, timestamp_ms: i64, generation: u64) {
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

    pub(super) fn prune(&mut self, now_ms: i64) {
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
