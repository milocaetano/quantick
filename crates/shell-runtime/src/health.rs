//! What the application says about its own health.
//!
//! [`HealthCounters::maybe_emit_summary`] is the `APP_HEALTH_SUMMARY`
//! line a validation run reads to decide whether a frame budget held. The
//! window's status bar reads the same counters, so the log line and the bar
//! answer one question from one set of facts.

use std::time::{Duration, Instant};

use quantick_chart::health_summary::{
    EnvelopePane, HealthReading, LiveEnvelope, ReplayFigures, WindowGeometry,
    record_worker_progress,
};
use quantick_chart_interaction::frame_plan::REPAINT_INTERVAL;
use quantick_chart_interaction::frame_stats::FrameStats;
use quantick_chart_interaction::frame_watch::{FrameStart, FrameWatch, StalledFrame};
use quantick_layers::ChartLayer;
use quantick_orderflow::ConfigDoor;
use quantick_orderflow::engine::OrderflowHealth;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::arrangement::windows::WindowId;

use crate::metrics;
use crate::window_capture::WindowCapture;
use crate::workspace_runtime::WorkspaceRuntime;

/// The health-summary cadence every worker owner is sampled at too.
const SUMMARY_INTERVAL: Duration = Duration::from_secs(2);

/// What the window measures about itself between perf summaries.
///
/// The window records frames into it each pass, its menu toggles the
/// status-bar readout and the control plane publishes it.
pub struct HealthCounters {
    pub frames: FrameStats,

    /// CPU time per frame (update + tessellation + paint, no vsync wait), from
    /// the toolkit. Separates "we are slow" from "we are waiting for the display".
    pub cpu_frames: FrameStats,

    /// What each frame's time went to, for the line a stalled one logs.
    watch: FrameWatch,

    /// Live trades taken in since the last perf summary, across every tab —
    /// what the window is ingesting, not what one market prints.
    pub trades_since_summary: u64,
    /// What the last summary said about the live envelope, so its warnings
    /// speak once per event.
    pub envelope: LiveEnvelope,
    pub last_summary: Instant,
    /// Whether the status bar shows the perf readings (View → perf readings).
    pub show_perf: bool,
}

impl Default for HealthCounters {
    /// A window that has measured nothing yet, perf readings shown.
    fn default() -> Self {
        Self {
            show_perf: true,
            frames: FrameStats::new(120),
            cpu_frames: FrameStats::new(120),
            watch: FrameWatch::new(REPAINT_INTERVAL),
            trades_since_summary: 0,
            envelope: LiveEnvelope::default(),
            last_summary: metrics::instant_now(),
        }
    }
}

impl HealthCounters {
    /// A frame begins: record the toolkit's time for the one before
    /// (`cpu_usage`, in seconds) and say so if that one stalled. Asked in every
    /// pass and for a hidden window too, whose ticks paint nothing; a second
    /// `pass` is the same frame.
    pub fn begin_frame(&mut self, pass: usize, cpu_usage: Option<f32>) {
        if pass > 0 {
            return;
        }
        // The toolkit repeats the last shown frame's time while hidden.
        let cpu_usage = cpu_usage.filter(|_| self.watch.is_shown());
        if let Some(cpu) = cpu_usage {
            self.cpu_frames.record(cpu * 1000.0);
        }
        let start = FrameStart {
            measured: cpu_usage.and_then(|cpu| Duration::try_from_secs_f32(cpu).ok()),
            thread_cpu: quantick_platform::current_thread_cpu_time(),
        };
        if let Some(stall) = self.watch.begin(metrics::instant_now(), start) {
            log_stall(&stall);
        }
    }

    /// `stage` ended in `window`; the time since the last call is its.
    pub fn stage_ended(&mut self, stage: &'static str, window: WindowId) {
        self.watch.ended(stage, window.0, metrics::instant_now());
    }

    /// The stages of `window` begin: this frame is shown.
    pub fn window_began(&mut self, window: WindowId) {
        self.watch.window_began(window.0, metrics::instant_now());
    }

    /// Periodically log a perf summary and warn on threshold breaches.
    ///
    /// The window's geometry is asked of `window` only when a summary is due;
    /// what the line says is [`HealthReading`]'s.
    pub fn maybe_emit_summary<S: TabShell>(
        &mut self,
        now: Instant,
        window: &dyn WindowCapture,
        runtime: &mut WorkspaceRuntime<S>,
    ) where
        S::Flow: ConfigDoor,
    {
        let elapsed = now - self.last_summary;
        if !emit_worker_progress_if_due(&runtime.tabs, elapsed) {
            return;
        }
        let book = runtime.active_tab_mut().tape_mut().health();
        let summary = reading(
            self,
            runtime,
            elapsed.as_secs_f64(),
            window.geometry(),
            book,
        );
        summary.log();
        summary.warn_breaches();
        let envelope = summary.envelope;

        self.envelope.warn(&envelope);
        self.trades_since_summary = 0;
        runtime.active_tab_mut().tape_mut().reset_summary_counters();
        self.last_summary = now;
    }
}

/// The line that names what held the window.
fn log_stall(stall: &StalledFrame) {
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "UI_FRAME_STALLED",
        total_ms = ms(stall.total),
        slowest = stall.slowest,
        slowest_ms = ms(stall.slowest_time),
        window = stall.window,
        after_stages_ms = ms(stall.after_stages),
        paint_ms = stall.paint.map(ms),
        thread_cpu_ms = stall.thread_cpu.map(ms),
        swallowed = stall.swallowed,
        action = "none",
        "a frame held the window"
    );
}

/// Every worker owner's progress, at the summary's cadence; `false` while
/// no summary is due.
fn emit_worker_progress_if_due<S: TabShell>(tabs: &Arrangement<Tab<S>>, elapsed: Duration) -> bool {
    if elapsed < SUMMARY_INTERVAL {
        return false;
    }
    if !tracing::enabled!(target: "quantick::app", tracing::Level::INFO) {
        return true;
    }
    for (tab_id, tab) in tabs.iter_with_ids() {
        for (pane, side) in tab.panes() {
            for (kind, progress) in pane.workers() {
                record_worker_progress(tab_id, pane.id, side.index(), kind, &progress);
            }
        }
    }
    true
}

/// What one summary reports, read off the window over the `seconds` since
/// the last. Frames and the trade rate are the window's; every market figure
/// is the *active* tab's, which is what is on screen.
fn reading<'a, S: TabShell>(
    health: &'a HealthCounters,
    runtime: &'a WorkspaceRuntime<S>,
    seconds: f64,
    geometry: WindowGeometry,
    book: OrderflowHealth,
) -> HealthReading<'a>
where
    S::Flow: ConfigDoor,
{
    let trades_per_s = health.trades_since_summary as f64 / seconds;
    let book_updates_per_s = book.depth_updates_since_summary as f64 / seconds;
    let tab = runtime.active_tab();
    let layers = tab.focused_pane().layer_read();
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
        book_queue_len: tab.book_queue_len(),
        book_channel_closed: tab.link.book.channel_closed_reported,
        style: &runtime.style,
        style_revision: runtime.style_revision,
        grid_enabled: layers.switched_on(ChartLayer::Grid, &runtime.style),
        time_grid_enabled: layers.switched_on(ChartLayer::TimeGrid, &runtime.style),
        replay,
        symbol: tab.core.symbol.as_str(),
        slow_frame_ms: metrics::SLOW_FRAME_MS,
        high_lag_ms: quantick_feed::timing::HIGH_LAG_MS,
    }
}

/// The health-and-history read view for control-plane projections.
#[derive(Clone, Copy)]
pub struct HealthReads<'a> {
    save_on_exit: bool,
    health: &'a HealthCounters,
    history: &'a quantick_session::HistorySettings,
}

impl<'a> HealthReads<'a> {
    /// Construct the read view over the window's health and history roots.
    pub fn new(
        save_on_exit: bool,
        health: &'a HealthCounters,
        history: &'a quantick_session::HistorySettings,
    ) -> Self {
        Self {
            save_on_exit,
            health,
            history,
        }
    }

    /// Save-on-exit and the performance overlay.
    pub fn workspace_flags(self) -> (bool, bool) {
        (self.save_on_exit, self.health.show_perf)
    }

    /// The window's history choices, which an operator without a mouse has
    /// to be able to read back after setting them.
    pub fn history(self) -> &'a quantick_session::HistorySettings {
        self.history
    }

    pub fn frame_metrics(self) -> quantick_control_handlers::health::FrameReading {
        quantick_control_handlers::health::FrameReading {
            wall_average_ms: self.health.frames.avg_ms(),
            wall_worst_ms: self.health.frames.worst_ms(),
            frames_per_second: self.health.frames.fps(),
            cpu_average_ms: self.health.cpu_frames.avg_ms(),
            cpu_worst_ms: self.health.cpu_frames.worst_ms(),
        }
    }
}
