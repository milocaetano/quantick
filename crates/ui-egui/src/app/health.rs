//! What the application says about its own health.
//!
//! [`HealthCounters::maybe_emit_summary`] is the `APP_HEALTH_SUMMARY`
//! line a validation run reads to decide whether a frame budget held, and
//! `status_model` is the same set of facts shaped for the status bar. They
//! sit together because they answer one question from one set of counters,
//! and because the log line and the bar must never be able to disagree.

use std::time::Instant;

use eframe::egui;

use crate::statusbar;
pub(super) use quantick_chart::health_summary::emit_style_changed;
use quantick_chart::health_summary::{
    EnvelopePane, HealthReading, LiveEnvelope, ReplayFigures, WindowGeometry,
};
use quantick_chart_interaction::frame_stats::FrameStats;
use quantick_layers::ChartLayer;
use quantick_orderflow::engine::OrderflowHealth;
use quantick_platform::ClientProbe;
use quantick_shell_runtime::metrics;

use super::workspace_runtime::WorkspaceRuntime;

/// What the window measures about itself between perf summaries.
///
/// Owned by this module, the only place the numbers are read together.
/// `frame` records into them each pass, `menu_bar` toggles the status-bar
/// readout and `control_host` publishes them.
pub(super) struct HealthCounters {
    pub(super) frames: FrameStats,

    /// CPU time per frame (update + tessellation + paint, no vsync wait), from
    /// eframe. Separates "we are slow" from "we are waiting for the display".
    pub(super) cpu_frames: FrameStats,

    /// Live trades taken in since the last perf summary, across every tab —
    /// what the window is ingesting, not what one market prints.
    pub(super) trades_since_summary: u64,
    /// What the last summary said about the live envelope, so its warnings
    /// speak once per event.
    pub(super) envelope: LiveEnvelope,
    pub(super) last_summary: Instant,
    // Whether the status bar shows the perf readings (View → perf readings).
    pub(super) show_perf: bool,
}

impl HealthCounters {
    /// A window that has measured nothing yet, perf readings shown.
    pub(super) fn new() -> Self {
        Self {
            show_perf: true,
            frames: FrameStats::new(120),
            cpu_frames: FrameStats::new(120),
            trades_since_summary: 0,
            envelope: LiveEnvelope::default(),
            last_summary: quantick_shell_runtime::metrics::instant_now(),
        }
    }

    /// Periodically log a perf summary and warn on threshold breaches.
    ///
    /// The clock and the context are read here; what the line says is
    /// [`HealthReading`]'s, built from those readings and the counters.
    pub(super) fn maybe_emit_summary(
        &mut self,
        now: Instant,
        ctx: &egui::Context,
        runtime: &mut WorkspaceRuntime,
        surface: Option<&ClientProbe>,
    ) {
        let elapsed = now - self.last_summary;
        if !worker_diagnostics::emit_if_due(&runtime.tabs, elapsed) {
            return;
        }
        let geometry = read_geometry(ctx, surface);
        let book = runtime.active_tab_mut().tape_mut().health();
        let summary = reading(self, runtime, elapsed.as_secs_f64(), geometry, book);
        summary.log();
        summary.warn_breaches();
        let envelope = summary.envelope;

        self.envelope.warn(&envelope);
        self.trades_since_summary = 0;
        runtime.active_tab_mut().tape_mut().reset_summary_counters();
        self.last_summary = now;
    }

    /// Everything the status bar reports this frame.
    ///
    /// Provenance (venue, symbol, transport, side honesty) is the market's and
    /// reads from the window; the price-scale hint is the *focused pane's*
    /// (§11), so it always describes the chart the user is working in.
    pub(super) fn status_model(
        &self,
        runtime: &WorkspaceRuntime,
        config: &quantick_stores::config::AppConfig,
    ) -> statusbar::StatusModel {
        let tab = runtime.active_tab();
        let pane = tab.focused_pane();
        let note = tab.side_note(config);
        statusbar::StatusModel {
            venue: if tab.link.replay.is_some() {
                "recording".to_owned()
            } else {
                tab.core.feed_display_name(config).to_owned()
            },
            symbol: tab.core.symbol.clone(),
            replay: tab.link.replay.as_ref().map(|link| (&link.status).into()),
            feed_arrival_ms: tab.link.trade_arrival_ms(),
            feed_latency: tab.link.latency_split(),
            tape_age_ms: tab.tape_age_at(metrics::wall_clock_ms()),
            deal_recording: statusbar::DealCell::of(tab.deal_recording_view()),
            deal_chip: tab.deal_chip(),
            side_note: note.clone().map(|(label, _)| label),
            side_detail: note.and_then(|(_, detail)| detail),
            // Provenance follows the active tab (§11), and so does the
            // simulated P&L: the cell speaks for the market on screen, never
            // for a background tab's position.
            // A broker account shown without its link says so where the P&L sits.
            sim_pnl: (runtime.broker.status_cell()).or_else(|| tab.paper.status_cell()),
            price_auto: pane.price_view.is_auto(),
            fps: self.frames.fps(),
            frame_avg_ms: self.frames.avg_ms(),
            frame_cpu_ms: self.cpu_frames.avg_ms(),
            show_perf: self.show_perf,
            saves_off: quantick_workspace::write_refusal::writes_refused()
                .map(|refused| refused.to_string()),
        }
    }
}

/// The window's geometry, from egui and from the platform's own answer.
fn read_geometry(ctx: &egui::Context, surface: Option<&ClientProbe>) -> WindowGeometry {
    // Read outside the `input` closure: egui holds one lock for the whole
    // of it, and reaching back into the context from inside deadlocks.
    let zoom = ctx.zoom_factor();
    let client = surface.and_then(ClientProbe::client_size_px);
    let (screen, scale, native_scale) = ctx.input(|input| {
        let size = input.content_rect().size();
        let native_scale = input.viewport().native_pixels_per_point;
        ([size.x, size.y], input.pixels_per_point(), native_scale)
    });
    WindowGeometry {
        screen,
        client,
        scale,
        native_scale,
        zoom,
    }
}

/// What one summary reports, read off the window over the `seconds` since
/// the last. Frames and the trade rate are the window's; every market figure
/// is the *active* tab's, which is what is on screen.
fn reading<'a>(
    health: &'a HealthCounters,
    runtime: &'a WorkspaceRuntime,
    seconds: f64,
    geometry: WindowGeometry,
    book: OrderflowHealth,
) -> HealthReading<'a> {
    let trades_per_s = health.trades_since_summary as f64 / seconds;
    let book_updates_per_s = book.depth_updates_since_summary as f64 / seconds;
    let tab = runtime.active_tab();
    let pane = tab.focused_pane();
    let replay = tab.link.replay.as_ref().map(|link| ReplayFigures {
        speed: link.status.speed,
        playing: link.status.playing,
        progress: link.status.progress(),
        played: link.status.played,
        total: link.status.total,
    });
    HealthReading {
        tab_count: runtime.tabs.len(),
        tab_id: runtime.tabs.active_id(),
        frames: &health.frames,
        cpu_frames: &health.cpu_frames,
        feed_arrival_ms: tab.link.trade_arrival_ms(),
        trades_per_s,
        live_trades: tab.link.live_trades,
        envelope: LiveEnvelope::observe(
            trades_per_s,
            book_updates_per_s,
            runtime.tabs.iter_with_ids().flat_map(|(tab_id, tab)| {
                tab.panes().map(move |(pane, _side)| EnvelopePane {
                    tab: tab_id,
                    pane: pane.id,
                    workers: pane.workers(),
                    retained_trades: pane.series.state.trades().len(),
                    retained_bars: pane.series.state.bars().len(),
                })
            }),
        ),
        flow: &tab.flow_pane.series.state,
        canvas_layout: tab.canvas.layout,
        geometry,
        time_pane: tab.time_pane().map(|pane| &pane.series.state),
        time_pane_count: tab.time_panes.len(),
        drawings: tab
            .panes()
            .map(|(pane, _)| pane.drawings.shown_count())
            .sum(),
        shared_drawings: tab
            .panes()
            .map(|(pane, _)| pane.drawings.shared_count())
            .sum(),
        book,
        book_updates_per_s,
        book_queue_len: tab.port.book_queue_len(),
        book_channel_closed: tab.link.book.channel_closed_reported,
        style: &runtime.style,
        style_revision: runtime.style_revision,
        grid_enabled: pane.layer_switched_on(ChartLayer::Grid, &runtime.style),
        time_grid_enabled: pane.layer_switched_on(ChartLayer::TimeGrid, &runtime.style),
        replay,
        symbol: tab.core.symbol.as_str(),
        slow_frame_ms: metrics::SLOW_FRAME_MS,
        high_lag_ms: quantick_feed::timing::HIGH_LAG_MS,
    }
}

mod worker_diagnostics;
