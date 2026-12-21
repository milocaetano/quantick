//! Recording into the history: snapshots, deltas, gaps and aggressions.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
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
        self.observe_heat_scale(timestamp_ms);
        self.counters.snapshots += 1;
        self.epoch = self.epoch.wrapping_add(1);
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
        self.observe_heat_scale(timestamp_ms);
        self.prune(timestamp_ms);
        Ok(outcome)
    }

    /// Measure the book's heat scale at `timestamp_ms`, a book stamp, when a
    /// measurement is due. A book holding nothing is measured again at the
    /// next stamp.
    pub(super) fn observe_heat_scale(&mut self, timestamp_ms: i64) {
        if self.heat_scales.due(timestamp_ms)
            && let Some(measured) = HeatScale::measure(self)
        {
            self.heat_scales.record(timestamp_ms, measured);
        }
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
}
