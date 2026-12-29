//! The window's side of the health reading: the geometry the summary asks
//! of the window, and the status bar's model over the same counters, so the
//! log line ([`quantick_shell_runtime::health`]) and the bar never disagree.

use eframe::egui;

use crate::statusbar;
use quantick_chart::health_summary::WindowGeometry;
use quantick_control_wire::settings_sections::SettingSwitch;
use quantick_platform::ClientProbe;
use quantick_shell_runtime::health::HealthCounters;
use quantick_shell_runtime::metrics;
use quantick_shell_runtime::window_capture::{CaptureTarget, WindowCapture};

use super::workspace_runtime::WorkspaceRuntime;

/// The window the summary reads: egui's context and the platform's probe.
pub(super) struct WindowReads<'a> {
    pub(super) ctx: &'a egui::Context,
    pub(super) surface: Option<&'a ClientProbe>,
}

impl WindowCapture for WindowReads<'_> {
    fn geometry(&self) -> WindowGeometry {
        // Read outside the `input` closure: egui holds one lock for the whole
        // of it, and reaching back into the context from inside deadlocks.
        let zoom = self.ctx.zoom_factor();
        let client = self.surface.and_then(ClientProbe::client_size_px);
        let (screen, scale, native_scale) = self.ctx.input(|input| {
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
    fn request_capture(&self, target: CaptureTarget<'_>) {
        super::screenshot::request_capture(self.ctx, target);
    }
}

/// Everything the status bar reports this frame.
///
/// Provenance (venue, symbol, transport, side honesty) is the market's and
/// reads from the window; the price-scale hint is the *focused pane's*
/// (§11), so it always describes the chart the user is working in.
pub(super) fn status_model(
    health: &HealthCounters,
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
        kill: runtime.kill_notice(),
        price_auto: pane.price_view_of(pane.axis_side()).is_auto(),
        fps: health.frames.fps(),
        frame_avg_ms: health.frames.avg_ms(),
        frame_cpu_ms: health.cpu_frames.avg_ms(),
        show_perf: runtime.switches.on(SettingSwitch::PerfReadings),
        saves_off: quantick_workspace::write_refusal::writes_refused()
            .map(|refused| refused.to_string()),
    }
}
