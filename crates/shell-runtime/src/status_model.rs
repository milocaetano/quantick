//! What the status bar reports: provenance, data honesty and performance,
//! read off the workspace and the health counters the log line uses
//! ([`crate::health`]), so the two never disagree.

use quantick_control_wire::settings_sections::SettingSwitch;
use quantick_feed::timing::ReplayFigures;
use quantick_replay::recorder::RecState;
use quantick_session::tab_shell::TabShell;
use quantick_sources::timing::FeedLatency;
use quantick_stores::config::AppConfig;

use crate::health::HealthCounters;
use crate::metrics;
use crate::workspace_runtime::WorkspaceRuntime;

/// Everything the bar shows this frame, precomputed by the app.
pub struct StatusModel {
    /// Display name of the venue (or the session, while replaying).
    pub venue: String,
    /// The streamed symbol.
    pub symbol: String,
    /// Replay speed/progress while a recording plays, `None` when live.
    pub replay: Option<ReplayFigures>,
    /// Exchange-to-screen delay observed when the newest trade arrived; `None`
    /// before the first live trade or while replaying (a recording has no lag
    /// to report).
    /// How late the newest print was when it reached the UI, as observed
    /// when it arrived. Frozen between prints — see [`quantick_feed::timing::tape_text`].
    pub feed_arrival_ms: Option<i64>,
    /// Wall clock minus the newest event's own timestamp, recomputed every
    /// frame. This is what catches a transport that stays open and stops
    /// delivering, which no error and no connection state reports.
    pub tape_age_ms: Option<i64>,
    /// Where that delay is being spent, when the provider can cut its own
    /// chain. `None` on a provider that cannot, and before the first sample.
    ///
    /// The cell shows the hop's name beside the figure and puts the numbers in
    /// the hover: a trader mid-session needs one word to know whether to look
    /// at their terminal or at this chart, and the breakdown only when they ask.
    pub feed_latency: Option<FeedLatency>,
    /// The deal recorder's cell — `REC 2 301 455 · 09:00:00 · file`, `REC
    /// off`, `RECORDED · day` — or none where the feed has no counter.
    pub deal_recording: Option<DealCell>,
    /// What the recorder has to say about the flow pane, beside that cell.
    pub deal_chip: Option<quantick_replay::recorder::DealChip>,
    /// Data-honesty label such as `side: inferred (tick rule)`, when the
    /// aggressor side is not venue truth.
    ///
    /// Short enough to sit beside the machinery readouts without pushing into
    /// them — the full story goes in [`StatusModel::side_detail`].
    pub side_note: Option<String>,
    /// The hover text behind [`StatusModel::side_note`], where the disclosure
    /// can be as long as it needs to be. `None` reuses the label itself.
    pub side_detail: Option<String>,
    /// The paper-trading cell: `SIM ±N pts` plus its sign for color, `None`
    /// while the simulator has never been touched (an idle chart owes no
    /// account line).
    pub sim_pnl: Option<(String, std::cmp::Ordering)>,
    /// The kill switch, for as long as it is on.
    pub kill: Option<quantick_paper::route::KillNotice>,
    /// Whether the price axis is auto-fitting.
    pub price_auto: bool,
    /// Rolling frames per second.
    pub fps: Option<f32>,
    /// Rolling mean frame time, in milliseconds.
    pub frame_avg_ms: Option<f32>,
    /// Rolling mean CPU cost per frame (update + tessellation + paint, no
    /// vsync wait), in milliseconds.
    pub frame_cpu_ms: Option<f32>,
    /// Whether the perf readings (fps, frame time, cpu) are shown
    /// (`window menu > Settings > Perf readings`).
    pub show_perf: bool,
    /// Why nothing is saved this session, when nothing is (decision DS7): a
    /// cell that stays on the line for as long as the session runs.
    pub saves_off: Option<String>,
}

/// The recording cell, with the state that colours it — red while the
/// counter is being written, amber while it is stale, quiet otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DealCell {
    pub text: String,
    pub tone: RecState,
}

impl DealCell {
    /// The cell for the recorder the chrome sees, or none where the view
    /// has no cell to show.
    #[must_use]
    pub fn of(view: Option<quantick_replay::recorder::RecordingView>) -> Option<Self> {
        let view = view?;
        Some(Self {
            text: view.status_cell()?,
            tone: view.state,
        })
    }
}

/// Everything the status bar reports this frame.
///
/// Provenance (venue, symbol, transport, side honesty) is the market's and
/// reads from the window; the price-scale hint is the *focused pane's*
/// (§11), so it always describes the chart the user is working in.
#[must_use]
pub fn status_model<S: TabShell>(
    health: &HealthCounters,
    runtime: &WorkspaceRuntime<S>,
    config: &AppConfig,
) -> StatusModel {
    let tab = runtime.active_tab();
    let pane = tab.focused_pane();
    let note = tab.side_note(config);
    StatusModel {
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
        deal_recording: DealCell::of(tab.deal_recording_view()),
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
