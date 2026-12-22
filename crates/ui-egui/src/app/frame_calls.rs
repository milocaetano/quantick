//! Frame calls borrow their feature owners; the window only lends them. A
//! frame stage's work lives here, one call from its arm in `frame.rs`.
use super::drawing_controller::{DrawingAccess, DrawingReadAccess};
use super::frame_tail::TailOutcome;
#[cfg(test)]
use super::paper_panel_effects::paper_panel_steps;
use super::paper_panel_effects::{begin_paper_panel_effects, finish_paper_panel_effects};
use super::{GatewayPort, QuantickApp, resolve_drawing_response, workspace_calls::WorkspaceCalls};
use crate::surfaces::replay_browser::ReplayBrowserExt as _;
use crate::surfaces::{HostEffect, SurfaceResponse, drawing_chrome::DrawingChromeExt as _};
use crate::{toolbar::ToolbarAction, toolrail::ToolRailExt as _};
use eframe::egui;
use quantick_control_wire::local_invoke::ActionOrigin::Human;
use quantick_session::window_act::WindowAct;
use quantick_shell_runtime::hand_calls;
use quantick_shell_runtime::metrics::instant_now;
use quantick_shell_runtime::ui_commands::{
    HandJournal, record_hand_event, settle_auto_rolls, settle_market_palette,
};
use quantick_ui_model::error::ModelError;
use quantick_ui_model::tab_layout::Tabs;
use quantick_ui_model::tool_rail::Effect;
use quantick_ui_model::{late_effects::LateEffects, strategy_popup::Intent::SettleArm};
use quantick_workspace::market_list::PaletteIntent;
use quantick_workspace::workspace_commit::DeskWrite;
use std::time::Instant;

pub(super) trait FrameCalls: GatewayPort {
    /// One toolbar side effect, which only the window carries out.
    fn toolbar_action(&mut self, action: ToolbarAction);

    fn expire_history_notes(&mut self, now: Instant) {
        for tab in self.workspace_calls().runtime.tabs.iter_mut() {
            tab.expire_history_note(now);
        }
    }
    fn drain_tabs(&mut self) {
        self.workspace_calls().drain_sources();
    }
    fn service_indicator_requests(&mut self) {
        let mut wiring = self.workspace_calls().bound().into_wiring();
        for call in wiring.service_indicator_requests() {
            _ = self.control_action(call.id, call.version, Human, call.input);
        }
    }
    /// The gateway's frame work, lent the window, when it has any.
    fn service_gateway(&mut self, ctx: &egui::Context) {
        super::control_host::lend_gateway(self, |access, desk| {
            if access.needs_frame_service() {
                access.begin_frame(desk.as_window(), &|| ctx.request_repaint());
            }
        });
    }
    /// The health line, from the counters over the bound workspace.
    fn emit_summary(&mut self, now: Instant, ctx: &egui::Context) {
        let calls = self.workspace_calls();
        let surface = calls.chrome.surface.as_ref();
        let window = super::window_health::WindowReads { ctx, surface };
        let runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        (calls.health).maybe_emit_summary(now, &window, runtime);
    }
    fn window_housekeeping(&mut self, now: Instant, ctx: &egui::Context) {
        self.emit_summary(now, ctx);
        self.maintain_workspace(ctx);
    }
    /// Keep the window size, flush a popup the trader just re-parked, and
    /// take the exit save on the closing frame; scalar work unless one is due.
    fn maintain_workspace(&mut self, ctx: &egui::Context) {
        self.commit_desk(DeskWrite::Frame(super::live_desk::frame_facts(ctx)));
    }
    /// Rail shortcuts (Esc, 1, 2) and the drawing keys.
    fn handle_market_keys(&mut self, ctx: &egui::Context, now: Instant) {
        let calls = self.workspace_calls();
        let surfaces = calls.surfaces;
        let mut chrome = calls.drawings.with(&mut surfaces.drawing_chrome);
        // The close or switch prompt, painted later this frame, answers Esc and Enter alone.
        if calls.chrome.window_menu.tab_workspace.asking() {
            return chrome.observe_paste_keys(ctx);
        }
        surfaces.toolrail.handle_keys(ctx);
        let alerts_open = surfaces.alerts.is_open();
        let effects = chrome.handle_drawing_keys(
            &mut DrawingAccess::new(&mut calls.runtime.tabs),
            &mut surfaces.toolrail,
            &mut *calls.audio.alerts,
            ctx,
            now,
            crate::dock::holds_pointer(&surfaces.dock.model_state, ctx, alerts_open),
        );
        let cancel_history = effects.cancel_history;
        super::drawing_controller::apply_effects(
            effects,
            &mut surfaces.toast,
            &mut surfaces.toolrail,
        );
        if cancel_history {
            _ = hand_calls::run(self.as_window(), quantick_control_wire::history::cancel());
        }
    }
    /// The tail's leftover responses; its popup Reload, journaled as the trader's hand.
    fn settle_tail(&mut self, (unsupported, reload, close): TailOutcome) -> Vec<SurfaceResponse> {
        if close {
            _ = hand_calls::window_act(self.as_window(), WindowAct::CloseReplay);
        }
        if let Some(reloaded) = reload {
            let mut calls = self.workspace_calls();
            (calls.owners_mut())
                .as_hand(|_, to| record_hand_event(to, HandJournal::Reload(&reloaded)));
        }
        unsupported
    }
    /// What the registered surfaces asked for, in the order it lands.
    fn apply_late_effects(&mut self, late: LateEffects) {
        self.alert_invokes(late.alert_invokes);
        if let Some(request) = late.alerts {
            let wiring = self.workspace_calls().bound().into_wiring();
            super::alerts_runtime::apply_alert_request(wiring, *request);
        }
        for action in late.indicator_actions {
            self.toolbar_action(action);
        }
        if let Some(style) = late.style {
            let _ = self.layers().apply_editor_style(style);
        }
        // After the assignment, never before: the log line reports the
        // appearance that is now in force, and the revision it landed on.
        if let Some(request) = late.log_style_change {
            self.layers().log_editor_style(request.applied_preset);
        }
        // The audition goes through the one speaker every armed instance
        // shares, and reports a sound that could not be heard exactly as a
        // missed signal would.
        if let Some(cue) = late.test_alert
            && let Some(note) = self.workspace_calls().audio.play(&[cue])
        {
            quantick_control_handlers::notify::toast(self.as_window(), note);
        }
        if let Some(request) = late.arm_strategy {
            let calls = self.workspace_calls();
            let tabs = &mut calls.runtime.tabs;
            let outcome = tabs.runtime_mut(tabs.active_index()).arm_strategy_instance(
                &mut *calls.audio.alerts,
                request.side,
                request.drawing,
                &request.form,
                request.label,
            );
            let outcome = outcome.map_err(ModelError::from);
            calls.surfaces.strategy_popup.update(SettleArm(outcome));
        }
        if let Some(request) = late.market {
            self.apply_palette_intent(request);
        }
        if let Some(change) = late.footprint {
            self.layers().apply_footprint_change(change);
        }
        for (tab, side) in late.undo_drawing {
            if let Some(tab) = self.workspace_calls().bound().runtime.tabs.by_id_mut(tab) {
                tab.undo_drawing(side);
            }
        }
    }
    /// Each alert command as the trader's hand, answered to the editor.
    fn alert_invokes(&mut self, invokes: Vec<quantick_control_wire::command::Invoke>) {
        for call in invokes {
            let answer = self.control_action(call.id, call.version, Human, call.input);
            self.workspace_calls().surfaces.alerts.settle_call(answer);
        }
    }
    /// What the replay browser asked for. A folder the trader just pointed it
    /// at is written down on the frame they pointed it, not at exit: "it
    /// forgot my folder again" must not be one crash away. The same for the
    /// tick that decides whether yesterday is on the chart: the browser owns
    /// the setting, so there is one place to pick the change up. A transport
    /// act runs its call as the trader's hand; opening a file has none.
    fn settle_replay_browser(&mut self, action: Option<crate::replay_view::ReplayAction>) {
        use crate::replay_view::ReplayAction::{Close, Control, Open};
        match action {
            Some(Open(request)) => {
                let calls = self.workspace_calls();
                calls
                    .runtime
                    .active_tab_mut()
                    .open_replay(calls.config, *request);
            }
            Some(Close) => _ = hand_calls::window_act(self.as_window(), WindowAct::CloseReplay),
            Some(Control(control)) => _ = hand_calls::replay_control(self.as_window(), control),
            None => {}
        }
        let browser = &mut self.workspace_calls().surfaces.replay_browser;
        if let Some(pick) = browser.take_folder_change() {
            self.commit_desk(DeskWrite::ReplayFolder(pick));
        }
        let browser = &mut self.workspace_calls().surfaces.replay_browser;
        if let Some(enabled) = browser.take_day_before_change() {
            self.commit_desk(DeskWrite::ReplayDayBefore(enabled));
        }
    }
    /// Everything the drawing rail asked for, in one place: a new rail action
    /// is a `tool_rail::Effect` whose arm here calls its headless owner, or the
    /// capability when MCP reaches it too, as `flip_rail_magnet` does. A star
    /// clicked this frame is on disk this frame: rebuilding the pinned rail
    /// after a crash is not a thing anyone should have to do twice.
    fn settle_drawing_rail(&mut self, response: SurfaceResponse) {
        let calls = self.workspace_calls();
        let tab = calls.runtime.active_tab_mut();
        let drawings = &mut tab.pane_mut(tab.focused_side()).drawings;
        let chrome = &mut calls.surfaces.drawing_chrome;
        for effect in response.model_effects {
            if let HostEffect::ToolRail(effects) = effect {
                for effect in effects {
                    match effect {
                        Effect::SetAllHidden(hidden) => drawings.set_all_hidden(hidden),
                        Effect::SetAllLocked(locked) => drawings.set_all_locked(locked),
                        Effect::SetManagerOpen(open) => chrome.set_manager_open(open),
                        Effect::UnknownFavorites(_) => {}
                    }
                }
            }
        }
        let toolrail = &mut self.workspace_calls().surfaces.toolrail;
        if toolrail.take_favorites_change() {
            self.commit_desk(DeskWrite::Favorites);
        }
        let toolrail = &mut self.workspace_calls().surfaces.toolrail;
        if let Some(on) = toolrail.take_magnet_request() {
            super::drawing_magnet::flip_rail_magnet(self, on);
        }
    }
    /// The dock's effects begin, then the alert manager draws: it draws every
    /// frame it is open, whichever way the dock pass ended.
    fn settle_dock(&mut self, ui: &mut egui::Ui, response: SurfaceResponse) {
        let ctx = &ui.ctx().clone();
        let calls = self.workspace_calls();
        let tabs = &mut calls.runtime.tabs;
        let mut begun =
            begin_paper_panel_effects(tabs, &mut calls.surfaces.replay_browser, response);
        if let Ok(effects) = begun.as_mut()
            && let Some(press) = effects.route.take()
        {
            calls.runtime.route(calls.config).press(press);
        }
        if begun.as_ref().is_ok_and(|effects| effects.open_alerts) {
            let open = quantick_control_wire::alerts::open();
            if let Err(refused) = self.control_action(open.id, open.version, Human, open.input) {
                let calls = self.workspace_calls();
                crate::surfaces::toast::note(
                    &mut calls.surfaces.toast,
                    refused.message,
                    instant_now(),
                );
            }
        }
        let calls = self.workspace_calls();
        let asked = super::alerts_runtime::after_dock(calls.runtime, calls.surfaces, ui);
        self.alert_invokes(asked);
        let Ok(response) = begun else { return };
        // The strategy editor is a window of the active tab's ticket, drawn
        // whatever the dock is showing and whether it is showing at all: it
        // is opened from the Trading tab but it does not belong to it, and a
        // trader who opens it and then looks at the ledger has not asked for
        // it to close.
        #[cfg(test)]
        paper_panel_steps::record("strategy-editor");
        let runtime = self.workspace_calls().bound().runtime;
        runtime.active_tab_mut().paper.draw_strategy_editor(ctx);
        #[cfg(test)]
        paper_panel_steps::record("strategy-editor-settled");
        let runtime = self.workspace_calls().runtime;
        let close = finish_paper_panel_effects(&mut runtime.tabs, &mut runtime.workspace, response);
        if close {
            _ = hand_calls::window_act(self.as_window(), WindowAct::CloseReplay);
        }
        let runtime = self.workspace_calls().runtime;
        #[cfg(test)]
        paper_panel_steps::record("trades-picker-poll");
        runtime.paper_settings().poll_trades_dir_picker();
        #[cfg(test)]
        paper_panel_steps::record("bundle-picker-poll");
        self.workspace_calls().into_bundle_adapter().poll_picker();
    }
    /// Floating drawing controls are registered after the opaque central
    /// canvas so they stay in front of the chart. That is why the drawing
    /// chrome is the one surface `Surfaces::draw_all` does not draw: it is
    /// anchored *to* the chart rather than floating over the window, so it is
    /// commanded by name from the frame instead.
    fn drawing_chrome(&mut self, ctx: &egui::Context, now: Instant, begin_text_edit: bool) {
        let calls = self.workspace_calls();
        let surfaces = calls.surfaces;
        let open = surfaces.alerts.is_editing();
        surfaces.drawing_chrome.frame_facts(begin_text_edit, open);
        let mut drawings = calls.drawings.with(&mut surfaces.drawing_chrome);
        let ask = drawings.draw_drawing_chrome(
            ctx,
            &DrawingReadAccess::new(&calls.runtime.tabs),
            &surfaces.toolrail,
            &calls.runtime.alerts.core.book,
        );
        resolve_drawing_response(self.as_window(), ask, now);
    }
    /// Every alarm raised this tick sounds, and the script alarms among them
    /// are journaled as the trader's hand.
    fn play_alerts(&mut self) {
        let mut calls = self.workspace_calls();
        let surfaces = &mut *calls.surfaces;
        let (toast, popup) = (&mut surfaces.toast, &mut surfaces.agent_popup);
        let (alerts, tabs) = (&mut calls.runtime.alerts, &mut calls.runtime.tabs);
        let frame = alerts.deliver(tabs, calls.audio);
        super::alerts_runtime::notify(toast, popup, frame.notices);
        let scripts = frame.scripts;
        if !scripts.is_empty() {
            let scripts = HandJournal::ScriptAlarms(&scripts);
            (calls.owners_mut()).as_hand(|_, to| record_hand_event(to, scripts));
        }
    }
    #[cfg(any(feature = "control-harness", test))]
    fn take_scenario_mark(&mut self) {
        let note = self.workspace_calls().control.scenarios.take_mark();
        if let Some(note) = note {
            self.take_mark((!note.is_empty()).then_some(note));
        }
    }
    fn apply_palette_intent(&mut self, intent: PaletteIntent) {
        let outcome = settle_market_palette(self.as_window(), intent);
        let owners = self.workspace_calls();
        let (palette, toast) = (
            &mut owners.surfaces.market_palette,
            &mut owners.surfaces.toast,
        );
        quantick_ui_model::market_palette::apply_palette_intent(
            outcome,
            |intent| {
                palette.update(intent);
            },
            |note| crate::surfaces::toast::note(toast, note, instant_now()),
        );
    }
    fn apply_feed_switch(&mut self) {
        let settled = settle_auto_rolls(self.as_window());
        if !settled.is_empty() {
            (self.workspace_calls().owners()).as_hand(|_, to| settled.journal(to));
        }
        quantick_ui_model::frame_settlement::apply_feed_switch(&mut self.workspace_calls());
    }
    #[cfg(test)]
    fn settle_paper_response_test(
        &mut self,
        response: crate::surfaces::SurfaceResponse,
    ) -> Result<(), Box<crate::surfaces::SurfaceResponse>> {
        let owners = self.workspace_calls();
        let tabs = &mut owners.runtime.tabs;
        let paper = begin_paper_panel_effects(tabs, &mut owners.surfaces.replay_browser, response)?;
        let close = finish_paper_panel_effects(tabs, &mut owners.runtime.workspace, paper);
        if close {
            _ = hand_calls::window_act(self.as_window(), WindowAct::CloseReplay);
        }
        Ok(())
    }
}

impl FrameCalls for QuantickApp {
    fn toolbar_action(&mut self, action: ToolbarAction) {
        self.apply_toolbar_action(action);
    }
}

impl quantick_ui_model::frame_settlement::IndicatorUpkeep for WorkspaceCalls<'_> {
    type View = egui::Context;
    fn reload_scripts(&mut self) {
        let runtime = &mut *self.runtime;
        let (panes, store) = (
            &mut Tabs(&mut runtime.tabs),
            runtime.workspace.files.layouts(),
        );
        let reload = quantick_ui_model::script_reload::reload_changed;
        reload(&mut runtime.indicators, panes, store, instant_now());
    }
    fn apply_pending_indicator_state(&mut self) {
        self.layout().apply_pending_indicator_state();
    }
    fn maintain_layers(&mut self, ctx: &egui::Context) {
        let settings = &mut self.surfaces.chart_settings.model_state;
        let pointer_down = ctx.input(|input| input.pointer.any_down());
        quantick_shell_runtime::layer_wiring::LayerWiring::of(self.runtime, settings)
            .maintain(pointer_down);
    }
}

impl WorkspaceCalls<'_> {
    fn drain_sources(&mut self) {
        // A reading arriving during the drain needs its market recorder already installed.
        super::deal_recording_wiring::ensure(self.runtime, self.chrome, self.config);
        self.health.trades_since_summary += self.runtime.drain_tabs(self.config);
    }
}
