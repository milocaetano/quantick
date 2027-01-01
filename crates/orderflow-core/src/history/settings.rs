//! Configuration updates and capture-bucket regrouping of the history.

use super::*;

impl<C: CaptureSettings> LiquidityHistory<C> {
    /// Apply non-structural settings and retention limits immediately.
    ///
    /// Changing `price_grouping` is rejected because retained runs are encoded
    /// in the old bucket space. Use
    /// [`reset_price_grouping`](Self::reset_price_grouping) first.
    pub fn update_config(&mut self, config: C) -> Result<(), HistoryError> {
        let config = config.sanitized();
        let next = config.capture();
        if next.price_grouping != self.capture.price_grouping {
            return Err(HistoryError::PriceGroupingResetRequired {
                current: self.capture.price_grouping,
                requested: next.price_grouping,
            });
        }
        // A new clustering window changes what "one cluster" means, so the
        // session scale restarts from the prints still retained (evicted prints cannot
        // be replayed). Other settings leave the scale alone: it is an accumulation.
        if next.bubble_cluster_ms != self.capture.bubble_cluster_ms {
            let mut scale = SessionScale::new(next.price_grouping, next.bubble_cluster_ms);
            for trade in &self.aggressions {
                scale.record(trade.timestamp_ms, trade.price, trade.quantity, trade.side);
            }
            self.scale = scale;
        }
        // A new heat profile reads the retained book again in its own cuts:
        // the scales measured in the old one go, and the book in hand is
        // measured now, so no cell paints old cuts on the new ramp.
        let reprofiled = next.heat_profile != self.capture.heat_profile;
        self.config = config;
        self.capture = next;
        if reprofiled {
            self.heat_scales.clear();
            if let Some(now_ms) = self.latest_book_ms {
                self.observe_heat_scale(now_ms);
            }
        }
        if let Some(now_ms) = self.latest_book_ms {
            self.prune(now_ms);
        } else if let Some(now_ms) = self.aggressions.back().map(|trade| trade.timestamp_ms) {
            self.prune(now_ms);
        }
        Ok(())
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
    pub fn resize_capture_grouping(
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
            previous: self.capture.price_grouping,
            current: grouping,
            dropped_runs: self.runs().count(),
            dropped_aggressions: if preserve_tape {
                0
            } else {
                self.aggressions.len()
            },
        };
        self.config.set_price_grouping(grouping);
        self.capture.price_grouping = grouping;
        self.scale = SessionScale::new(grouping, self.capture.bubble_cluster_ms);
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
            self.earliest_stream_ms = None;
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
        self.heat_scales.clear();
        self.coverage.clear();
        self.book_eviction = None;
        self.memory_cut_ms = None;
        self.truncated_through_ms = None;
        self.gaps.clear();
        self.pending_gap = None;
        self.epoch = self.epoch.wrapping_add(1);
        Ok(reset)
    }

    /// Keep every print at or after `from_ms` past the print count cap
    /// ([`CaptureConfig::max_aggressions`]); retention and the byte cap
    /// ([`CaptureConfig::max_history_bytes`]) still apply.
    ///
    /// The worker protects the live half of the drawn tape: a count cap a
    /// busy book outruns inside the window would evict prints from the
    /// tape's front on every delta, so the tape could never continue its
    /// sealed cells. Takes effect at the next record.
    pub fn protect_prints_from(&mut self, from_ms: Option<i64>) {
        self.protected_from_ms = from_ms;
    }
}
