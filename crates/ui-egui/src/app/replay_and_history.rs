//! Replay transport, history back-fill, alarms, and the harness hooks that
//! script all three.
//!
//! Two owners share the file because they share a frame phase, not a
//! subject. [`AlertState`] is the alarm sink and the one rule about it: a
//! sound that did not reach the trader is reported, never assumed. The
//! [`Harness`] methods are the per-frame *appliers* the frame runs once
//! each, reading at most one hook and either doing its one thing against the
//! active tab or returning. Neither sees the window: the frame hands them the
//! tabs and the config and posts whatever they hand back.
#[cfg(any(feature = "scenario-harness", test))]
use eframe::egui;

use crate::config::AppConfig;
#[cfg(any(feature = "scenario-harness", test))]
use crate::harness::Harness;
#[cfg(any(feature = "scenario-harness", test))]
use crate::loading::LoadingTask;
#[cfg(any(feature = "scenario-harness", test))]
use crate::pane::ChartPane;
use crate::replay_view::ReplayAction;
#[cfg(any(feature = "scenario-harness", test))]
use crate::scene_painter::EguiRect;
use crate::shell::Tab;

use quantick_control_handlers::replay::{ReplayTransport, ReplayTransportPort};
#[cfg(any(feature = "scenario-harness", test))]
use quantick_feed::ReplayControl;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_feed::history_reach::ReachOutcome;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_ui_model::harness::{
    ContextMenuPane, HISTORY_NOTE_HOOK_FRAMES, LOAD_OLDER_CANDLES_HOOK_FRAMES,
    LOAD_OLDER_HOOK_FRAMES,
};

#[cfg(any(feature = "scenario-harness", test))]
use super::arrangement_host::ArrangementHost;

pub(super) use quantick_alerts::delivery::AlertState;

/// Carry out what the replay interface asked for, on the tab it addresses.
/// Whether the action reached its destination. Only a transport control
/// can fail to — its queue may be full — and the one caller that gets a
/// single shot at it (the scripted seek) reads this before spending it.
pub(super) fn apply_replay_action(tab: &mut Tab, config: &AppConfig, action: ReplayAction) -> bool {
    match action {
        ReplayAction::Open(request) => {
            tab.open_replay(config, *request);
            true
        }
        ReplayAction::Close => {
            tab.close_replay(config);
            true
        }
        ReplayAction::Control(control) => tab.port.send_control(control),
    }
}

/// `replay.transport.set` reaches each tab's transport and the browser's folder.
impl ReplayTransportPort for super::workspace_calls::WorkspaceCalls<'_> {
    fn replay_transport(&mut self, index: usize) -> Option<&mut dyn ReplayTransport> {
        Some(&mut self.runtime.tabs.get_mut(index)?.port)
    }
    fn replay_folder(&self) -> std::path::PathBuf {
        let folder = &self.surfaces.replay_browser.model_state.folder;
        folder.trim().into()
    }
}

/// Where a scripted right-click should land to reach `pane`'s menu on
/// `flow`, the active tab's flow pane.
///
/// Uses geometry published by the draw; `None` until that geometry exists.
#[cfg(any(feature = "scenario-harness", test))]
pub(crate) fn context_menu_point(pane: ContextMenuPane, flow: &ChartPane) -> Option<egui::Pos2> {
    match pane {
        ContextMenuPane::Axis => Some(flow.frame.price_gutter?.egui().center()),
        ContextMenuPane::Time => Some(flow.frame.time_strip?.egui().center()),
        ContextMenuPane::Indicator => flow.first_indicator_pane_center(),
        ContextMenuPane::Chart | ContextMenuPane::Tape => {
            let rect = flow.frame.chart_rect?.egui();
            let [x, y] = quantick_ui_model::harness::context_menu_canvas_position(
                pane,
                rect.min.into(),
                rect.size().into(),
                flow.frame.lane_divider_x,
            )?;
            Some(egui::pos2(x, y))
        }
    }
}

#[cfg(any(feature = "scenario-harness", test))]
fn active_with_id(tabs: &mut ArrangementHost) -> (u64, &mut Tab) {
    let index = tabs.active_index();
    (tabs.id_at(index), tabs.runtime_mut(index))
}

#[cfg(any(feature = "scenario-harness", test))]
impl Harness {
    /// Where `QUANTICK_POINTER` puts the mouse this frame, in window points.
    ///
    /// Resolved against the *drawing* area rather than the whole chart, so a
    /// fraction means a place among the candles whatever share of the canvas
    /// the live lane has taken, and against `flow` — the active tab's flow
    /// pane — for the same reason [`context_menu_point`]
    /// does: one canvas per capture. `None` until the pane has drawn once:
    /// there is no candle area to be a fraction of before then, and guessing
    /// one would park the pointer somewhere the author did not ask for.
    pub(crate) fn scripted_pointer_pos(&self, flow: &ChartPane) -> Option<egui::Pos2> {
        let [fx, fy] = self.pointer()?;
        let candles =
            crate::bands::drawing_area(flow.frame.chart_rect?.egui(), flow.frame.candles_right);
        Some(egui::pos2(
            candles.left() + fx * candles.width(),
            candles.top() + fy * candles.height(),
        ))
    }

    /// Deliver the parked pointer, every frame it is parked, and the stress
    /// run's scripted hand when `QUANTICK_STRESS_INPUT` armed one.
    pub(crate) fn push_scripted_input(
        &mut self,
        tabs: &mut ArrangementHost,
        raw_input: &mut egui::RawInput,
    ) {
        let (_, tab) = active_with_id(tabs);
        tab.paper.account_mut().report.push_scroll_probe(raw_input);
        let flow = &tab.flow_pane;
        if let Some(position) = self.scripted_pointer_pos(flow) {
            raw_input.events.push(egui::Event::PointerMoved(position));
        }
        if let Some(stress) = self.stress_input.as_mut() {
            stress.drive(flow, raw_input);
        }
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
    /// series: `ChartPane::reset_series` hands back a fresh `Viewport`, which a
    /// replay autostart does before its first frame. A zoom set at boot was
    /// therefore thrown away, and every scripted capture of a recorded session
    /// photographed the default zoom rather than the one it asked for.
    ///
    /// A run with neither variable set does nothing here.
    pub(crate) fn apply_scripted_view(&self, tabs: &mut ArrangementHost) {
        let (width, pan) = self.scripted_view();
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
    /// Goes through [`crate::shell::Tab::request_older_history`] — the very function the
    /// toolbar button calls — rather than reaching for the feed command itself,
    /// so a run under this hook exercises the trader's path including its
    /// loading indicator, and cannot drift from it.
    ///
    /// One page per frame at most: the pages are answered asynchronously and
    /// the feed serves one request at a time, so firing them together would
    /// have every page after the first refused and answered empty — a capture
    /// of the drop path rather than of the feature.
    pub(crate) fn apply_load_older(&mut self, tabs: &mut ArrangementHost, config: &AppConfig) {
        use LoadingTask::{History, HistoryRebuild};
        let Some(pages) = self.load_older_pages() else {
            return;
        };
        let (_, tab) = active_with_id(tabs);
        if tab.flow_pane.slots() == 0 {
            // Nothing charted yet. Wait, but not forever.
            if self.spend_load_older_frame().gave_up {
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
        self.load_older_page_sent();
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
    pub(crate) fn apply_history_note_hook(&mut self, tabs: &mut ArrangementHost) {
        let Some(end) = self.history_note_ending() else {
            return;
        };
        if self.spend_history_note_frame().gave_up {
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
    /// Same shape and same reasons as [`Self::apply_load_older`], against a
    /// different record: it goes through `Act::LoadOlderCandles`
    /// rather than the feed command, so a run under this hook exercises the
    /// trader's own path; it waits, because there is nothing to reach back
    /// *from* until the opening request has landed; and it gives up rather
    /// than hanging a capture on a venue that never answers.
    pub(crate) fn apply_load_older_candles(
        &mut self,
        tabs: &mut ArrangementHost,
        config: &AppConfig,
    ) {
        let Some(spans) = self.load_older_candle_spans() else {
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
            if self.spend_load_older_candles_frame().gave_up {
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
            if self.spend_load_older_candles_frame().gave_up {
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
            self.load_older_candles_span_sent();
        } else if self.spend_load_older_candles_frame().gave_up {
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
    pub(crate) fn apply_replay_restart(&mut self, tabs: &mut ArrangementHost, config: &AppConfig) {
        let Some(after) = self.replay_restart_after() else {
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
        if apply_replay_action(tab, config, ReplayAction::Control(ReplayControl::Restart)) {
            self.replay_restart_taken();
        }
    }
}
