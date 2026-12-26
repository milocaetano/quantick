//! Feeding the engine: trades for the aggression overlay and validated depth events into history.
use std::time::Instant;

use quantick_engine::Trade;
use quantick_orderbook::{DepthEvent, DepthResyncReason, DepthStatus};
use rust_decimal::Decimal;

use super::auto_base::{capture_base, snapshot_reference_price};
use super::book_rows::snapshot_ends;
use super::{BookEngine, CaptureStatus};
use crate::HistoryStatus;
use crate::rebuild_cause::Invalidation;

impl BookEngine {
    /// Record a factual aggregate trade for the aggression overlay and the
    /// book's drop labels.
    ///
    /// Aggressions come from the trade stream the chart already consumes, so
    /// the bubble layer records with L2 capture off.
    pub(super) fn record_print(&mut self, trade: &Trade) {
        if self.config.records_prints() {
            self.history.record_aggression(trade);
            // The live half draws this print immediately; the revision only schedules the
            // settled half's next cadence rebuild (and its retention pruning).
            self.mark_settled_dirty();
        }
    }

    /// Deterministic shorthand for tests that do not inspect arrival latency.
    #[cfg(test)]
    pub fn handle_depth_event(&mut self, event: DepthEvent) {
        let received_at_ms = match &event {
            DepthEvent::Snapshot { observed_at_ms, .. } => *observed_at_ms,
            DepthEvent::Update { event_time_ms, .. } => *event_time_ms,
            DepthEvent::Status { .. } => 0,
        };
        self.handle_depth_event_at(event, received_at_ms);
    }

    /// Count a depth update the worker received at `at`, for its duty cycle.
    pub fn note_depth_received(&mut self, at: Instant) {
        self.rebuilds.duty.received(at);
    }

    /// Note that a frame published at `at` covers every update received.
    pub fn note_depth_projected(&mut self, at: Instant) {
        self.rebuilds.duty.projected(at);
    }

    /// Apply one synchronized feed event observed by the UI at `received_at_ms`.
    pub fn handle_depth_event_at(&mut self, event: DepthEvent, received_at_ms: i64) {
        let (symbol, generation) = match &event {
            DepthEvent::Status {
                symbol, generation, ..
            }
            | DepthEvent::Snapshot {
                symbol, generation, ..
            }
            | DepthEvent::Update {
                symbol, generation, ..
            } => (symbol, *generation),
        };
        if !self.config.enabled {
            return;
        }
        if !symbol.eq_ignore_ascii_case(&self.symbol) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_SYMBOL_MISMATCH",
                expected_symbol = self.symbol.as_str(),
                got_symbol = symbol.as_str(),
                generation,
                action = "ignore_event",
                "ignored order-book event for another symbol"
            );
            return;
        }
        let minimum_generation = self
            .latest_generation
            .unwrap_or(self.generation_floor)
            .max(self.generation_floor);
        if generation < minimum_generation {
            tracing::debug!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_STALE_GENERATION",
                symbol = self.symbol.as_str(),
                generation,
                generation_floor = self.generation_floor,
                latest_generation = self.latest_generation,
                minimum_generation,
                action = "ignore_event",
                "ignored queued event from a stopped depth task"
            );
            return;
        }
        self.latest_generation = Some(generation);
        match &event {
            DepthEvent::Snapshot {
                effective_at_ms, ..
            } => self.note_print_record_at(*effective_at_ms),
            DepthEvent::Update { event_time_ms, .. } => self.note_print_record_at(*event_time_ms),
            DepthEvent::Status { .. } => {}
        }

        match event {
            DepthEvent::Status { status, .. } => self.handle_status(generation, status),
            DepthEvent::Snapshot {
                observed_at_ms,
                effective_at_ms,
                price_step,
                snapshot,
                ..
            } => {
                self.invalidate_projection(Invalidation::Snapshot);
                self.last_snapshot_observed_ms = Some(observed_at_ms);
                // Remember both, so the tape's own grid can size the bucket
                // later without a second snapshot, and so a venue that did
                // state a tick keeps precedence over one derived from prints.
                if let Some(step) = price_step.filter(|step| *step > Decimal::ZERO) {
                    self.venue_price_step = Some(step);
                }
                // Read once: the helper walks every level on both sides (a full Binance
                // snapshot is five thousand a side); a snapshot with no levels keeps the last price.
                self.reference_price = snapshot_reference_price(&snapshot).or(self.reference_price);
                self.snapshot_ends = snapshot_ends(&snapshot);
                // Size the bucket before the capture's first snapshot: from the stated tick,
                // else the asset price; skipped once the user picks a base by hand.
                if self.auto_base
                    && matches!(self.history.status(), HistoryStatus::Empty)
                    && let Some((base, source)) = capture_base(price_step, self.reference_price)
                {
                    self.apply_auto_base(base, source);
                }
                if let Err(error) =
                    self.history
                        .install_snapshot(effective_at_ms, generation, snapshot)
                {
                    self.log_history_error("snapshot", generation, &error);
                    self.mark_gap_at_latest("snapshot_rejected");
                    self.status = CaptureStatus::Error;
                } else {
                    self.latest_arrival_latency_ms =
                        crate::feed_lag_ms(received_at_ms, Some(observed_at_ms));
                    self.mark_settled_dirty();
                    tracing::info!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "HEATMAP_SNAPSHOT_APPLIED",
                        symbol = self.symbol.as_str(),
                        generation,
                        observed_at_ms,
                        effective_at_ms,
                        bid_levels = self.history.book().bid_count(),
                        ask_levels = self.history.book().ask_count(),
                        coverage = ?self.history.book().coverage(),
                        action = "open_coverage",
                        "book snapshot installed in heatmap history"
                    );
                }
            }
            DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            } => {
                // An empty delta confirms an unchanged book. With no book to
                // confirm (before a snapshot, after a gap) it is no evidence
                // of anything: drop it without a warning, a gap or a status.
                let confirmation = delta.bids().is_empty() && delta.asks().is_empty();
                if confirmation && !self.history.is_synchronized() {
                    return;
                }
                match self.history.apply_delta(event_time_ms, &delta) {
                    Ok(_) => {
                        self.latest_arrival_latency_ms =
                            crate::feed_lag_ms(received_at_ms, Some(event_time_ms));
                        if !confirmation {
                            self.depth_updates = self.depth_updates.saturating_add(1);
                            self.depth_updates_since_summary =
                                self.depth_updates_since_summary.saturating_add(1);
                        }
                        // Settled heat ends open runs at the book clock, so a
                        // confirmation marks it dirty too (coalesced by the cache).
                        self.mark_settled_dirty();
                    }
                    Err(error) => {
                        self.log_history_error("delta", generation, &error);
                        self.mark_gap_at_latest("delta_rejected");
                        // `apply_delta` may have opened the gap before returning
                        // its error, so force the discontinuity visible even if
                        // `mark_gap_at_latest` found it already open.
                        self.invalidate_projection(Invalidation::DeltaRejected);
                        self.status = CaptureStatus::Error;
                    }
                }
            }
        }
    }

    fn handle_status(&mut self, generation: u64, status: DepthStatus) {
        self.status = match status {
            DepthStatus::Connecting => CaptureStatus::Connecting,
            DepthStatus::Buffering { .. } => CaptureStatus::Buffering,
            DepthStatus::SnapshotFetching { .. } => CaptureStatus::SnapshotFetching,
            DepthStatus::Synchronized { last_update_id, .. } => CaptureStatus::Live {
                generation,
                last_update_id,
            },
            DepthStatus::Resyncing { reason } => {
                let reason = resync_reason_code(&reason);
                self.mark_gap_at_latest(reason);
                CaptureStatus::Resyncing { reason }
            }
            DepthStatus::Disconnected { error_class } => {
                self.mark_gap_at_latest(error_class);
                CaptureStatus::Disconnected { error_class }
            }
            DepthStatus::Stopped => CaptureStatus::Disabled,
        };
    }

    pub(super) fn mark_gap_at_latest(&mut self, reason: &'static str) {
        let Some(timestamp_ms) = self.history.latest_book_ms() else {
            return;
        };
        if matches!(self.history.status(), HistoryStatus::Gap { .. }) {
            return;
        }
        if let Err(error) = self.history.mark_gap(timestamp_ms, reason) {
            self.log_history_error("gap", self.latest_generation.unwrap_or(0), &error);
        } else {
            self.mark_settled_dirty();
            self.invalidate_projection(Invalidation::Gap);
        }
    }
}

fn resync_reason_code(reason: &DepthResyncReason) -> &'static str {
    match reason {
        DepthResyncReason::SnapshotTooOld { .. } => "snapshot_too_old",
        DepthResyncReason::SequenceGap { .. } => "sequence_gap",
        DepthResyncReason::SnapshotAttemptsExhausted { .. } => "snapshot_attempts_exhausted",
        DepthResyncReason::SourceRestarted { cause } => cause,
    }
}
