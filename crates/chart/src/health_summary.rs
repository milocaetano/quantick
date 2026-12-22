//! The `APP_HEALTH_SUMMARY` line, the warnings its figures call for, and
//! `CANDLE_STYLE_CHANGED`; the live envelope observed over the window's
//! panes, and the `APP_WORKER_PROGRESS` line each worker writes.
//!
//! Contract: `ui-egui` reads the window into a [`HealthReading`] at summary
//! cadence; this module decides what the line says and which thresholds are
//! breached. The field names, their order and the `quantick::app` target are
//! read by name by `tools/live_envelope/frame_timing.py`,
//! `tools/stress/replay_stress.py` and `ui-egui`'s layer_control and
//! worker_progress tests; `tests/health_summary_fields.rs` pins them.
//! Thresholds arrive as figures, so the chart never depends on the feed.

use quantick_backpressure::envelope::watch::{EnvelopeReading, EnvelopeWatch, rate_class};
use quantick_backpressure::progress::ProgressSnapshot;
use quantick_chart_interaction::frame_stats::FrameStats;
use quantick_orderflow::TapeAge;
use quantick_orderflow::engine::OrderflowHealth;
use quantick_workspace::canvas_layout::CanvasLayout;

use crate::state::ChartState;
use crate::style::{CandlePreset, ChartStyle};

/// The window's own geometry, because a chart that lays out wider than the
/// surface it is painted on loses its right edge — the toolbar's layer
/// group, the price axis, the live strip and the dock all live there — and
/// nothing else in the summary would say so.
///
/// `client` is the platform's *own* answer, not `screen * scale`: that
/// product is algebraically the same number as `screen` beside it and could
/// never contradict anything, which would make the whole block decoration.
/// Two independent readings, so the line can be read for whether they agree
/// — and by the time it is written a correction may already have restored
/// that agreement, which `WINDOW_SCALE_CORRECTED` is the record of.
#[derive(Debug, Clone, Copy)]
pub struct WindowGeometry {
    /// Points, `[w, h]`.
    pub screen: [f32; 2],
    /// Physical pixels, `[w, h]`, when the platform answers.
    pub client: Option<[f32; 2]>,
    pub scale: f32,
    pub native_scale: Option<f32>,
    pub zoom: f32,
}

/// A replay's playback, while one plays on the active tab.
#[derive(Debug, Clone, Copy)]
pub struct ReplayFigures {
    pub speed: f32,
    pub playing: bool,
    pub progress: f32,
    pub played: usize,
    pub total: usize,
}

/// One summary's readings. Frames, the trade rate and the envelope are the
/// window's; every market figure is the *active* tab's, which is what is on
/// screen.
pub struct HealthReading<'a> {
    pub tab_count: usize,
    pub tab_id: u64,
    pub frames: &'a FrameStats,
    /// CPU time per frame, no vsync wait.
    pub cpu_frames: &'a FrameStats,
    pub feed_arrival_ms: Option<i64>,
    /// Live trades per second across every tab since the last summary.
    pub trades_per_s: f64,
    pub live_trades: u64,
    pub envelope: EnvelopeReading,
    /// The active tab's FLOW pane.
    pub flow: &'a ChartState,
    pub canvas_layout: CanvasLayout,
    pub geometry: WindowGeometry,
    pub time_pane: Option<&'a ChartState>,
    pub time_pane_count: usize,
    /// Drawings shown, and shared, summed over the tab's panes.
    pub drawings: usize,
    pub shared_drawings: usize,
    pub book: OrderflowHealth,
    /// Depth updates per second on the active tab since the last summary.
    pub book_updates_per_s: f64,
    pub book_queue_len: usize,
    pub book_channel_closed: bool,
    pub style: &'a ChartStyle,
    pub style_revision: u64,
    /// Whether the focused pane has the price and time grids switched on.
    pub grid_enabled: bool,
    pub time_grid_enabled: bool,
    pub replay: Option<ReplayFigures>,
    pub symbol: &'a str,
    pub slow_frame_ms: f32,
    /// Trade and depth arrival past this is a breach.
    pub high_lag_ms: i64,
}

/// A threshold the readings crossed, with the figure that crossed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Breach {
    SlowFrames {
        frame_avg_ms: f32,
    },
    HighTradeLag {
        feed_lag_ms: i64,
    },
    HeatmapHighArrival {
        book_arrival_ms: i64,
    },
    /// Losses only: folding is the expected steady state on a busy tape and
    /// loses nothing, so it would send an operator to fix what is not
    /// broken. The fold count still rides in the summary.
    ProjectionCapped {
        dropped_cells: usize,
        dropped_liquidity_events: usize,
    },
}

impl HealthReading<'_> {
    fn frame_avg_ms(&self) -> f32 {
        self.frames.avg_ms().unwrap_or(0.0)
    }

    /// Every threshold crossed, in the order the warnings are written.
    #[must_use]
    pub fn breaches(&self) -> Vec<Breach> {
        let mut breaches = Vec::new();
        let frame_avg_ms = self.frame_avg_ms();
        if frame_avg_ms > self.slow_frame_ms {
            breaches.push(Breach::SlowFrames { frame_avg_ms });
        }
        if let Some(feed_lag_ms) = self.feed_arrival_ms
            && feed_lag_ms > self.high_lag_ms
        {
            breaches.push(Breach::HighTradeLag { feed_lag_ms });
        }
        if let Some(book_arrival_ms) = self.book.arrival_latency_ms
            && self.book.enabled
            && book_arrival_ms > self.high_lag_ms
        {
            breaches.push(Breach::HeatmapHighArrival { book_arrival_ms });
        }
        if self.book.dropped_cells > 0 || self.book.dropped_liquidity_events > 0 {
            breaches.push(Breach::ProjectionCapped {
                dropped_cells: self.book.dropped_cells,
                dropped_liquidity_events: self.book.dropped_liquidity_events,
            });
        }
        breaches
    }

    /// The `APP_HEALTH_SUMMARY` line itself.
    pub fn log(&self) {
        let replay = self.replay.as_ref();
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "APP_HEALTH_SUMMARY",
            // Frames and the trade rate are the window's; every market figure
            // below is the *active* tab's, which is what is on screen.
            tabs = self.tab_count,
            tab = self.tab_id,
            fps = self.frames.fps().unwrap_or(0.0) as i64,
            frame_avg_ms = self.frame_avg_ms(),
            frame_cpu_ms = self.cpu_frames.avg_ms().unwrap_or(0.0),
            frame_worst_ms = self.frames.worst_ms().unwrap_or(0.0),
            feed_arrival_ms = self.feed_arrival_ms,
            trades_per_s = self.trades_per_s,
            live_trades = self.live_trades,
            worker_backlog = self.envelope.backlog,
            worker_parked = self.envelope.parked,
            worker_deferred = self.envelope.deferred,
            worker_coalesced = self.envelope.coalesced,
            worker_output_blocked = self.envelope.output_blocked,
            retained_trades = self.envelope.retained_trades,
            live_rate = self.envelope.live_rate,
            bar_spec = self.flow.spec().summary(),
            // Both facts the tape states about its own prices — the grid they
            // land on and the magnitude they land at — and the row width the
            // ladder ended up drawing from them. A validation run reads all
            // three: the first two are the sizing rule's whole input, so
            // without them a run can see that rows are 1.00 and not why, and
            // cannot tell "the chart has not been told a tick yet" from "the
            // chart is drawing rows finer than the instrument can trade at".
            tape_price_step = self
                .flow
                .tape_price_step()
                .map_or_else(|| "unknown".to_owned(), |step| step.to_string()),
            tape_reference_price = self
                .flow
                .tape_reference_price()
                .map_or_else(|| "unknown".to_owned(), |price| price.to_string()),
            footprint_rows = %self.flow.footprint_group(),
            canvas_layout = ?self.canvas_layout,
            screen_pt_w = self.geometry.screen[0],
            screen_pt_h = self.geometry.screen[1],
            client_px_w = self.geometry.client.map(|[w, _]| w),
            client_px_h = self.geometry.client.map(|[_, h]| h),
            scale = self.geometry.scale,
            native_scale = self.geometry.native_scale,
            zoom_factor = self.geometry.zoom,
            time_pane_spec = self.time_pane.map(|state| state.spec().summary()),
            time_pane_count = self.time_pane_count,
            // Drawings are a per-frame, O(objects) paint cost, and the shared
            // ones are additionally reprojected on every other pane of the
            // tab. Counting them here is what lets a frame-cost reading be
            // attributed instead of guessed — and it is the only way a
            // headless run can prove the drawing overlay is populated at all.
            drawings = self.drawings,
            shared_drawings = self.shared_drawings,
            book_enabled = self.book.enabled,
            book_status = self.book.status,
            book_generation = self.book.generation,
            book_last_update_id = self.book.last_update_id,
            book_last_event_ms = self.book.last_event_ms,
            book_snapshot_observed_ms = self.book.last_snapshot_observed_ms,
            book_arrival_ms = self.book.arrival_latency_ms,
            // How far the newest print sits behind the instant the lane calls
            // now. It is the pixel gap between the last bubble and the tape's
            // right edge, in milliseconds: a number, so "the bubbles are
            // trailing" can be measured rather than argued about.
            //
            // A distance between two *venue* clocks, not staleness against
            // this machine's. A dead session stops both, so this figure
            // freezes rather than growing — `feed_arrival_ms` above is the one
            // that answers "is anything still arriving".
            tape_age_ms = self.book.tape_age.map(|age| match age {
                TapeAge::Behind(ms) | TapeAge::NothingYet(ms) => ms,
            }),
            tape_age_kind = self.book.tape_age.map(|age| match age {
                TapeAge::Behind(_) => "behind",
                TapeAge::NothingYet(_) => "nothing_yet",
            }),
            book_updates_per_s = self.book_updates_per_s,
            book_updates_total = self.book.depth_updates,
            book_queue_len = self.book_queue_len,
            book_channel_closed = self.book_channel_closed,
            book_bid_levels = self.book.bid_levels,
            book_ask_levels = self.book.ask_levels,
            heatmap_active_levels = self.book.active_levels,
            heatmap_archived_runs = self.book.archived_runs,
            aggression_count = self.book.aggression_count,
            heatmap_history_bytes = self.book.history_bytes,
            heatmap_cells = self.book.projection_cells,
            heatmap_aggressions = self.book.projection_aggressions,
            heatmap_liquidity_events = self.book.projection_liquidity_events,
            heatmap_effective_grouping = %self.book.effective_grouping,
            heatmap_effective_grouping_multiple = self.book.effective_grouping_multiple,
            heatmap_dropped_cells = self.book.dropped_cells,
            heatmap_folded_aggressions = self.book.folded_aggressions,
            heatmap_dropped_liquidity_events = self.book.dropped_liquidity_events,
            heatmap_projection_ms = self.book.projection_ms,
            heatmap_live_ms = self.book.live_ms,
            heatmap_projection_builds = self.book.projection_builds,
            heatmap_projection_cache_hits = self.book.projection_cache_hits,
            heatmap_config_revision = self.book.config_revision,
            heatmap_snapshots = self.book.snapshots,
            heatmap_gaps = self.book.gaps,
            heatmap_aggressions_evicted = self.book.aggressions_evicted,
            heatmap_runs_evicted = self.book.runs_evicted,
            candle_style_revision = self.style_revision,
            candle_preset = CandlePreset::detect(&self.style.candles)
                .map_or("custom", CandlePreset::log_value),
            candle_body_mode = ?self.style.candles.body_mode,
            candle_fill_opacity = self.style.candles.fill_opacity,
            candle_outline_opacity = self.style.candles.outline_opacity,
            candle_outline_width_px = self.style.candles.outline_width,
            chart_background_enabled = self.style.canvas.background_enabled,
            chart_grid_enabled = self.grid_enabled,
            chart_time_grid_enabled = self.time_grid_enabled,
            replay_active = replay.is_some(),
            replay_speed = replay.map(|r| r.speed),
            replay_playing = replay.map(|r| r.playing),
            replay_progress = replay.map(|r| r.progress),
            replay_played = replay.map(|r| r.played),
            replay_total = replay.map(|r| r.total),
            action = "observe",
            "application health summary"
        );
    }

    /// The warnings [`Self::breaches`] calls for, one line each.
    pub fn warn_breaches(&self) {
        for breach in self.breaches() {
            self.warn(breach);
        }
    }

    fn warn(&self, breach: Breach) {
        match breach {
            Breach::SlowFrames { frame_avg_ms } => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "APP_SLOW_FRAMES",
                frame_avg_ms,
                threshold_ms = self.slow_frame_ms,
                heatmap_enabled = self.book.enabled,
                heatmap_projection_ms = self.book.projection_ms,
                heatmap_cells = self.book.projection_cells,
                action = "inspect_render_budget",
                "slow frames: the chart is not keeping up"
            ),
            Breach::HighTradeLag { feed_lag_ms } => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "APP_HIGH_TRADE_LAG",
                feed_lag_ms,
                threshold_ms = self.high_lag_ms,
                action = "inspect_trade_connection",
                "high feed lag: trades are arriving well behind their timestamps"
            ),
            Breach::HeatmapHighArrival { book_arrival_ms } => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_HIGH_ARRIVAL",
                symbol = self.symbol,
                book_arrival_ms,
                threshold_ms = self.high_lag_ms,
                book_status = self.book.status,
                action = "inspect_depth_connection",
                // Arrival, not age: this is how late the newest accepted
                // depth event was when it reached us, an observation frozen
                // at that moment. A book that stops updating keeps its last
                // figure — the tape-age readout is what catches that.
                "order-book events are arriving late"
            ),
            Breach::ProjectionCapped {
                dropped_cells,
                dropped_liquidity_events,
            } => tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_PROJECTION_CAPPED",
                symbol = self.symbol,
                dropped_cells,
                dropped_liquidity_events,
                // Not "group harder". Grouping is exactly what the trader is
                // complaining about when marks read as one blob, and the
                // aggression budget no longer discards anything to begin with —
                // it folds, and says how much it folded. What is worth widening
                // is the budget or the pane, so that is what this names.
                action = "increase_grouping_or_reduce_retention",
                "heatmap depth primitive cap dropped items"
            ),
        }
    }
}

/// `CANDLE_STYLE_CHANGED`: the candle look after a change, and the preset it
/// matches (`applied_preset` when one was just applied).
pub fn emit_style_changed(style: &ChartStyle, revision: u64, applied_preset: Option<CandlePreset>) {
    let candles = &style.candles;
    let preset = applied_preset
        .or_else(|| CandlePreset::detect(candles))
        .map_or("custom", CandlePreset::log_value);
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "CANDLE_STYLE_CHANGED",
        revision = revision,
        preset,
        body_mode = ?candles.body_mode,
        fill_opacity = candles.fill_opacity,
        outline_opacity = candles.outline_opacity,
        outline_width_px = candles.outline_width,
        body_width_fraction = candles.body_width_frac,
        wick_mode = ?candles.wick_color_mode,
        wick_width_px = candles.wick_width,
        chart_background_enabled = style.canvas.background_enabled,
        chart_grid_enabled = style.canvas.grid_enabled,
        chart_time_grid_enabled = style.canvas.time_grid_enabled,
        action = "redraw_only",
        "candle appearance changed"
    );
}

/// One pane's share of the live envelope: who it is, its workers' progress
/// by kind, and the tape it retains.
pub struct EnvelopePane<W> {
    pub tab: u64,
    pub pane: u64,
    pub workers: W,
    pub retained_trades: usize,
    pub retained_bars: usize,
}

/// The live envelope, observed at summary cadence, and its warnings, said
/// once per event.
///
/// Window-wide on purpose. The rest of the summary speaks for the active
/// tab, but an overflow in a background tab's pane is an overflow all the
/// same, so every queue figure sums, and the retained tape maxes, over every
/// pane of every tab. The one exception is the depth rate the live-rate class
/// reads, which is the active tab's.
#[derive(Default)]
pub struct LiveEnvelope {
    watch: EnvelopeWatch,
}

impl LiveEnvelope {
    /// Sum every pane's workers, keep the pane retaining the most tape, and
    /// classify the measured rates.
    #[must_use]
    pub fn observe<W>(
        window_trades_per_s: f64,
        active_depth_per_s: f64,
        panes: impl IntoIterator<Item = EnvelopePane<W>>,
    ) -> EnvelopeReading
    where
        W: IntoIterator<Item = (&'static str, ProgressSnapshot)>,
    {
        let mut reading = EnvelopeReading {
            live_rate: rate_class(window_trades_per_s, active_depth_per_s),
            ..EnvelopeReading::default()
        };
        for pane in panes {
            for (_kind, progress) in pane.workers {
                reading.add(&progress);
            }
            if reading.retained_owner.is_none() || pane.retained_trades > reading.retained_trades {
                reading.retained_trades = pane.retained_trades;
                reading.retained_bars = pane.retained_bars;
                reading.retained_owner = Some((pane.tab, pane.pane));
            }
        }
        reading
    }

    /// Warn about what `reading` shows that the last one did not.
    pub fn warn(&mut self, reading: &EnvelopeReading) {
        self.watch.warn(reading);
    }
}

/// The `APP_WORKER_PROGRESS` line: one owned worker's progress, attributed
/// to its tab, pane, side and kind.
pub fn record_worker_progress(
    tab: u64,
    pane: u64,
    side: usize,
    kind: &str,
    progress: &ProgressSnapshot,
) {
    // Serialization happens only every two seconds, after releasing the ledger.
    // An internal JSON payload preserves typed unavailable/invalid age readings.
    let observation = serde_json::to_string(progress)
        .unwrap_or_else(|error| format!("unserializable worker observation: {error}"));
    tracing::info!(target: "quantick::app", schema_version = 1_u8,
        event_code = "APP_WORKER_PROGRESS", tab, pane, side, kind,
        instance = progress.instance, clock_unit = "ns",
        observation = %observation, "owned worker progress");
}

#[cfg(test)]
#[path = "health_summary_fixture_tests.rs"]
mod fixture;

#[cfg(test)]
#[path = "health_summary_tests.rs"]
mod health_summary_tests;
