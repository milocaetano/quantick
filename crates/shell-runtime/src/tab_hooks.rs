//! The harness hooks that script the tab on screen: its view, "+ older",
//! "+ older candles", the history note, a replay's restart and a synthetic
//! venue history. Each is run by the frame once, reads at most one hook and
//! either does its one thing against the active tab or returns. Owner:
//! `quantick-shell-runtime`.
#![cfg(any(feature = "harness", test))]

use quantick_chart::loading::LoadingTask;
use quantick_replay::clock::ReplayControl;
use quantick_replay::clock::ReplayTransport;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::history_reach::ReachOutcome;
use quantick_stores::config::AppConfig;
use quantick_ui_model::harness::{
    HISTORY_NOTE_HOOK_FRAMES, HookValues, LOAD_OLDER_CANDLES_HOOK_FRAMES, LOAD_OLDER_HOOK_FRAMES,
};
use quantick_workspace::arrangement::Arrangement;

use crate::workspace_runtime::WorkspaceRuntime;

fn active_with_id<S: TabShell>(tabs: &mut Arrangement<Tab<S>>) -> (u64, &mut Tab<S>) {
    let index = tabs.active_index();
    (tabs.id_at(index), tabs.runtime_mut(index))
}

/// The scripted view hooks (`QUANTICK_CANDLE_WIDTH`, `QUANTICK_PAN_PX`),
/// re-applied every frame to the first visible context candle pane beside
/// a tape-only flow pane, or to the flow pane in ordinary mode.
///
/// Every frame rather than once at boot, for two reasons. A pan needs bars
/// to move over and at boot there are none — repeating it is what makes
/// `QUANTICK_PAN_PX=-9000` mean "as far left as it goes" whatever the
/// zoom: each frame pushes, the per-frame clamp holds, and the view settles
/// on the projection margin.
///
/// And the view is *rebuilt* under both hooks by anything that re-cuts the
/// series: `ChartPane::reset_series` reopens the `Viewport`, which a
/// replay autostart does before its first frame. A zoom set at boot was
/// once thrown away there, and every scripted capture of a recorded session
/// photographed the default zoom rather than the one it asked for.
///
/// A run with neither variable set does nothing here.
pub fn apply_scripted_view<S: TabShell>(harness: &HookValues, tabs: &mut Arrangement<Tab<S>>) {
    let (width, pan) = harness.scripted_view();
    if width.is_none() && pan.is_none() {
        return;
    }
    let tab = active_with_id(tabs).1;
    let pane = if tab.shows_context_charts() && tab.tape().cached_config().tape_only() {
        &mut tab.time_panes[0]
    } else {
        &mut tab.flow_pane
    };
    if let Some(px) = width {
        pane.model.viewport.open_at_px_per_bar(px);
    }
    let slots = pane.slots();
    if let Some(dx) = pan
        && slots > 0
    {
        pane.model.viewport.pan_pixels(dx, slots);
    }
}

/// The `QUANTICK_LOAD_OLDER` hook: press "+ older" this many times, once
/// the chart has something to page back from.
///
/// Goes through [`Tab::request_older_history`] — the very function the
/// toolbar button calls — rather than reaching for the feed command itself,
/// so a run under this hook exercises the trader's path including its
/// loading indicator, and cannot drift from it.
///
/// One page per frame at most: the pages are answered asynchronously and
/// the feed serves one request at a time, so firing them together would
/// have every page after the first refused and answered empty — a capture
/// of the drop path rather than of the feature.
pub fn apply_load_older<S: TabShell>(
    harness: &mut HookValues,
    tabs: &mut Arrangement<Tab<S>>,
    config: &AppConfig,
) {
    use LoadingTask::{History, HistoryRebuild};
    let Some(pages) = harness.load_older_pages() else {
        return;
    };
    let (_, tab) = active_with_id(tabs);
    if tab.flow_pane.slots() == 0 {
        // Nothing charted yet. Wait, but not forever.
        if harness.spend_load_older_frame().gave_up {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LOAD_OLDER_AUTOSTART_GAVE_UP",
                pages,
                frames_waited = LOAD_OLDER_HOOK_FRAMES,
                action = "chart_left_as_it_is",
                "QUANTICK_LOAD_OLDER found no bars to page back from"
            );
        }
        return;
    }
    if tab.loading.is_active(History) || tab.loading.is_active(HistoryRebuild) {
        // A page or its publication is still pending. An early live print
        // can supply bars before the initial recut is ready; keep the
        // action owed until request_older_history can admit it.
        return;
    }
    tab.request_older_history(config);
    harness.load_older_page_sent();
}

/// The `QUANTICK_HISTORY_NOTE` hook: the sentence a settled reach leaves,
/// held up over a chart for as long as the hook's budget lasts.
///
/// Re-applied every frame rather than raised once, the way
/// `QUANTICK_PAN_PX` re-applies its drag — and for a reason a one-shot
/// could not survive. Switching source clears the note along with the run
/// that raised it, exactly as it should: a new market has nothing to say
/// about the last one's press. But a launch under `QUANTICK_REPLAY_AUTOSTART`
/// *is* a source switch, arriving a second after the first bars, so a note
/// raised once was swept away before any shutter could open on it.
///
/// Holding it re-raises only while it is absent, so the surface itself is
/// unchanged — the same sentence, from the same call, in the same lane.
/// When the budget runs out the note keeps its ordinary
/// [`quantick_session::HISTORY_NOTE_LINGER`] from the last raise and then leaves
/// on its own, so even a hooked run photographs a note that expires.
pub fn apply_history_note_hook<S: TabShell>(
    harness: &mut HookValues,
    tabs: &mut Arrangement<Tab<S>>,
) {
    let Some(end) = harness.history_note_ending() else {
        return;
    };
    if harness.spend_history_note_frame().gave_up {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HISTORY_NOTE_HOOK_RELEASED",
            ending = end.action(),
            frames_held = HISTORY_NOTE_HOOK_FRAMES,
            action = "note_left_to_expire",
            "QUANTICK_HISTORY_NOTE let go of its sentence"
        );
        return;
    }
    let (_, tab) = active_with_id(tabs);
    // Nothing charted yet, or the note is already up: nothing to raise.
    //
    // And never while a request is out. Paired with `QUANTICK_LOAD_OLDER`
    // — which the harness table pairs it with — the press clears the note
    // and sends a real `load_older`, and re-raising here would paint a
    // settled verdict over a request still in flight, with the spinner
    // turning above it. That is the dishonesty this branch removes, and a
    // hook has no business manufacturing it for a capture.
    if tab.flow_pane.slots() == 0
        || tab.core.session.history_note().is_some()
        || tab.loading.is_active(LoadingTask::History)
    {
        return;
    }
    // The ending's real sentence, from the chart's real oldest print.
    let oldest = tab
        .flow_pane
        .series
        .state
        .trades()
        .first()
        .map(|trade| trade.timestamp_ms);
    let outcome = ReachOutcome::ended(tab.core.session.main_history_reach(), end, oldest);
    let tz = tab.core.session.history_frame().tz;
    let note = outcome.sentence(|ms| quantick_engine::civil::fmt_weekday_minute(ms, tz));
    tab.raise_history_note(note);
}

/// The `QUANTICK_LOAD_OLDER_CANDLES` hook: the history menu's "+ older
/// candles" entry, pressed without a hand, once per frame at most.
///
/// Same shape and same reasons as [`apply_load_older`], against a
/// different record: it goes through `Act::LoadOlderCandles`
/// rather than the feed command, so a run under this hook exercises the
/// trader's own path; it waits, because there is nothing to reach back
/// *from* until the opening request has landed; and it gives up rather
/// than hanging a capture on a venue that never answers.
pub fn apply_load_older_candles<S: TabShell>(
    harness: &mut HookValues,
    tabs: &mut Arrangement<Tab<S>>,
    config: &AppConfig,
) {
    let Some(spans) = harness.load_older_candle_spans() else {
        return;
    };
    let (tab_id, tab) = active_with_id(tabs);
    let capabilities = tab.capabilities(config);
    // Waiting costs budget, but a *slower* budget. A span really being
    // fetched is the feature working, and charging it at the same rate as
    // an empty chart would give up around the fourth of the documented
    // thirteen spans. Charging it nothing, though, is how a venue that
    // simply never answers hangs a capture run for the life of the
    // process — which is the exact failure this counter exists to bound,
    // and what the doc above promises it does. So a fetching frame spends
    // one tick of a budget scaled to how long fetching legitimately takes.
    if tab.loading.is_active(LoadingTask::VenueHistory) {
        if harness.spend_load_older_candles_frame().gave_up {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LOAD_OLDER_CANDLES_AUTOSTART_GAVE_UP",
                spans,
                frames_waited = LOAD_OLDER_CANDLES_HOOK_FRAMES,
                reason = "venue_never_answered",
                action = "chart_left_as_it_is",
                "QUANTICK_LOAD_OLDER_CANDLES gave up waiting for a span to arrive"
            );
        }
        return;
    }
    if !tab.older_candles(capabilities).is_available() {
        // Nothing to reach back *from* yet, or the venue's record starts
        // here. Both are worth waiting a bounded while for, and both end
        // the same way; the log names what the tab held so an operator can
        // tell them apart.
        if harness.spend_load_older_candles_frame().gave_up {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LOAD_OLDER_CANDLES_AUTOSTART_GAVE_UP",
                spans,
                frames_waited = LOAD_OLDER_CANDLES_HOOK_FRAMES,
                candles_held = tab.core.session.venue_candles_held(),
                ohlcv_history = capabilities.ohlcv_history,
                action = "chart_left_as_it_is",
                "QUANTICK_LOAD_OLDER_CANDLES found nothing to reach back from"
            );
        }
        return;
    }
    // Only a request that actually went out costs a *span*. A full command
    // channel is a busy frame, not a span delivered, and counting it as one
    // would quietly shorten the reach the operator asked for — but it still
    // costs a frame of budget, or a permanently saturated channel leaves
    // the hook armed for the life of the process with nothing ever logged.
    let act = quantick_session::Act::LoadOlderCandles { tab_id };
    if tab.run_session(Some(config), act).sent {
        harness.load_older_candles_span_sent();
    } else if harness.spend_load_older_candles_frame().gave_up {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "LOAD_OLDER_CANDLES_AUTOSTART_GAVE_UP",
            spans,
            frames_waited = LOAD_OLDER_CANDLES_HOOK_FRAMES,
            reason = "request_never_queued",
            action = "chart_left_as_it_is",
            "QUANTICK_LOAD_OLDER_CANDLES could not get a request out"
        );
    }
}

/// The `QUANTICK_REPLAY_RESTART_AFTER` hook: press the transport's own
/// Restart once the session has closed that many round trips.
///
/// The seek is the only way to put a closed trade ahead of the tape the
/// chart holds — the recording starts over, the round trips stay in the
/// ledger because they happened, and their fills are now at instants no
/// bar on screen covers. That is the state the marks used to stack on
/// the edge bar in, and it takes a click on a transport button a
/// scripted capture cannot make. Nothing happens without a recording
/// playing: there is no timeline to seek on a live feed.
///
/// Consumed once, whether or not the trades ever arrived — an env var
/// is a request for this run, not a standing rule.
pub fn apply_replay_restart<S: TabShell>(harness: &mut HookValues, tabs: &mut Arrangement<Tab<S>>)
where
    S::Port: ReplayTransport,
{
    let Some(after) = harness.replay_restart_after() else {
        return;
    };
    let (_, tab) = active_with_id(tabs);
    if tab.link.replay.is_none() || tab.paper.session_trades().len() < after {
        return;
    }
    // Spent only once the transport took it. A hook that cleared itself
    // on a dropped command would leave the capture photographing an
    // un-seeked timeline while the harness believed otherwise; the next
    // frame simply tries again.
    if tab.port.send_control(ReplayControl::Restart) {
        harness.replay_restart_taken();
    }
}

/// The `QUANTICK_VENUE_HISTORY_DEMO` hook: a venue candle prefix in front
/// of the bars cut from prints, delivered through the very path a feed's
/// reply takes, so what is photographed is the real seam and the real
/// loading state rather than a picture of them.
pub fn apply_venue_history_demo<S: TabShell>(
    harness: &mut HookValues,
    runtime: &mut WorkspaceRuntime<S>,
) {
    let bars = runtime.active_tab().flow_pane.series.state.bars().len();
    let Some((candles, slice)) = harness
        .venue_history_demo()
        .and_then(|demo| demo.stage(bars))
    else {
        return;
    };
    harness.venue_history_demo_staged();
    deliver_synthetic_prefix(runtime, candles, slice);
}

/// Deliver `candles` of [`quantick_ui_model::harness::demo::synthetic_prefix`]
/// before the first engine bar. Returns whether the candles were delivered: without a bar to sit them
/// in front of there is no seam to anchor on, and a caller that promised a
/// long history in its caption had better wait rather than photograph a
/// short one.
pub fn deliver_synthetic_prefix<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    candles: i64,
    slice: quantick_sources::ohlcv::OhlcvSlice,
) -> bool {
    let tab_id = runtime.tabs.active_id();
    let tab = runtime.active_tab_mut();
    let Some(first) = tab.flow_pane.series.state.bars().first() else {
        return false;
    };
    let interval = quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS;
    let bars =
        quantick_ui_model::harness::demo::synthetic_prefix(first.open_time, first.open, candles);
    tab.deliver_ohlcv_slice(tab_id, interval, bars, slice);
    true
}
