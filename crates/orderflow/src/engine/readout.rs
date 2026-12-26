//! Read-only views of the engine: health counters, the published snapshot and its bounded ladder.
use std::sync::Arc;

use quantick_orderbook::BookLevel;
use rust_decimal::Decimal;

use super::{
    BookEngine, BookLadder, BookPublished, BookRows, LADDER_LEVELS_PER_SIDE, OrderflowHealth,
};
use crate::HistoryStatus;

impl BookEngine {
    pub fn reset_summary_counters(&mut self) {
        self.depth_updates_since_summary = 0;
    }

    #[must_use]
    pub fn health(&self) -> OrderflowHealth {
        let (generation, last_update_id, last_event_ms) = match self.history.status() {
            HistoryStatus::Synced {
                generation,
                last_update_id,
                last_event_ms,
            } => (Some(generation), last_update_id, Some(last_event_ms)),
            HistoryStatus::Gap {
                from_generation, ..
            } => (
                from_generation,
                self.history.book().last_update_id(),
                self.history.latest_book_ms(),
            ),
            HistoryStatus::Empty => (None, None, None),
        };
        let counters = self.history.counters();
        OrderflowHealth {
            enabled: self.config.enabled,
            status: self.status.code(),
            generation,
            last_update_id,
            last_event_ms,
            arrival_latency_ms: self.latest_arrival_latency_ms,
            tape_age: self.history.tape_age(),
            bid_levels: self.history.book().bid_count(),
            ask_levels: self.history.book().ask_count(),
            active_levels: self.history.active_level_count(),
            archived_runs: self.history.archived_run_count(),
            aggression_count: self.history.aggression_count(),
            history_bytes: self.history.approximate_history_bytes(),
            projection_cells: self.stats.cells,
            projection_aggressions: self.stats.aggressions,
            projection_liquidity_events: self.stats.liquidity_events,
            dropped_cells: self.stats.dropped_cells,
            folded_aggressions: self.stats.folded_aggressions,
            floored_quantity: self.stats.floored_quantity,
            dropped_liquidity_events: self.stats.dropped_liquidity_events,
            effective_grouping: self.stats.effective_grouping,
            effective_grouping_multiple: self.stats.effective_grouping_multiple,
            projection_ms: self.stats.projection_ms,
            live_ms: self.stats.live_ms,
            projection_builds: self.projection_builds,
            projection_cache_hits: self.projection_cache_hits,
            config_revision: self.config_revision,
            last_snapshot_observed_ms: self.last_snapshot_observed_ms,
            depth_updates: self.depth_updates,
            depth_updates_since_summary: self.depth_updates_since_summary,
            snapshots: counters.snapshots,
            gaps: counters.gaps,
            aggressions_evicted: counters.aggressions_evicted,
            runs_evicted: counters.runs_evicted,
        }
    }

    /// Snapshot everything the UI needs, cheap enough to run per event batch.
    #[must_use]
    pub fn published(&self) -> BookPublished {
        BookPublished {
            status: self.status.clone(),
            health: self.health(),
            // Gated on visibility, not capture: a recorder nobody watches must not pay
            // for these pixels. Any flow layer, not just the depth map, because this
            // instant anchors the tape; read off `latest_ms` so a prints-only chart has a now.
            live_end_ms: if self.config.any_layer_enabled() {
                self.history.latest_ms()
            } else {
                None
            },
            base_price_grouping: self.config.price_grouping,
            frame: self.last_frame.clone(),
            trail_frame: self.trail_frame(),
            past_tape: self.view.held.as_ref().map(|held| Arc::clone(held.shown())),
            tape_retained_from_ms: self.history.tape_retained_from_ms(),
            ladder: self.ladder(),
            rows: self.book_rows().map(Arc::new),
            rebuilds: Arc::new(self.rebuilds.clone()),
        }
    }

    /// The book in view by the depth map's rows, while that map is shown.
    fn book_rows(&self) -> Option<BookRows> {
        let book = self.history.book();
        let shown = self.config.depth_visible() && book.is_initialized();
        let step = self.stats.effective_grouping;
        shown.then(|| {
            BookRows::of(
                (book, self.snapshot_ends),
                self.view.price_window,
                step,
                self.venue_price_step,
            )
        })?
    }

    /// Cut the bounded ladder for [`Self::published`]: the best-first levels
    /// of each side clipped to the last known view window, plus the raw best
    /// bid/ask. Runs per event batch, so the work is bounded by construction:
    /// at most [`LADDER_LEVELS_PER_SIDE`] levels per side are visited through
    /// `BTreeMap::range` — never a full book scan.
    fn ladder(&self) -> Option<Arc<BookLadder>> {
        // Visibility, not capture: with the map hidden nothing consumes the
        // ladder, so the per-batch copy is pure waste.
        if !self.config.depth_visible() || !self.history.book().is_initialized() {
            return None;
        }
        let book = self.history.book();
        // Book levels were validated on ingestion, so this cannot fail; `filter_map` is
        // just the non-panicking way to say so.
        let level =
            |(&price, &quantity): (&Decimal, &Decimal)| BookLevel::new(price, quantity).ok();
        let (bids, asks): (Vec<BookLevel>, Vec<BookLevel>) = match self.view.price_window {
            Some((low, high)) => (
                book.bids()
                    .range(low..=high)
                    .rev()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
                book.asks()
                    .range(low..=high)
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
            ),
            None => (
                book.bids()
                    .iter()
                    .rev()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
                book.asks()
                    .iter()
                    .take(LADDER_LEVELS_PER_SIDE)
                    .filter_map(level)
                    .collect(),
            ),
        };
        Some(Arc::new(BookLadder {
            best_bid: book.best_bid(),
            best_ask: book.best_ask(),
            bids,
            asks,
        }))
    }
}
