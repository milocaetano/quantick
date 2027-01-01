//! Frame calls borrow their feature owners; the window only lends them. A
//! frame stage's work lives here, one call from its arm in `frame.rs`.
use super::drawing_controller::{DrawingAccess, DrawingReadAccess};
use super::frame_tail::TailOutcome;
#[cfg(test)]
use super::paper_panel_effects::paper_panel_steps;
use super::paper_panel_effects::{begin_paper_panel_effects, finish_paper_panel_effects};
use super::{GatewayPort as _, QuantickApp, resolve_drawing_response};
use crate::surfaces::{HostEffect, SurfaceResponse, drawing_chrome::DrawingChromeExt as _};
use crate::toolrail::ToolRailExt as _;
use eframe::egui;
use quantick_paper::route::RoutePress;
use quantick_session::close_queue::CloseAnswer;
use quantick_session::window_act::WindowAct;
use quantick_shell_runtime::frame_upkeep::{HandJournal, record_hand_event, settle_auto_rolls};
use quantick_shell_runtime::hand_calls::{self, Hand as _};
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::layout_ops::LayoutPanes as _;
use quantick_ui_model::replay_browser::Effects;
use quantick_ui_model::tab_layout::Tabs;
use quantick_ui_model::tool_rail::Effect;
use quantick_ui_model::{late_effects::LateEffects, strategy_popup::Intent::SettleArm};
use quantick_workspace::market_list::PaletteIntent;
use quantick_workspace::workspace_commit::DeskWrite;
use std::time::Instant;

pub(super) fn expire_history_notes(app: &mut QuantickApp, now: Instant) {
    for tab in app.runtime.tabs.iter_mut() {
        tab.expire_history_note(now);
    }
}

pub(super) fn drain_tabs(app: &mut QuantickApp) {
    // A reading arriving during the drain needs its market recorder already installed.
    super::deal_recording_wiring::ensure(&mut app.runtime, &app.chrome, &app.config);
    app.health.trades_since_summary += app.runtime.drain_tabs(&app.config);
}

pub(super) fn service_indicator_requests(app: &mut QuantickApp) {
    let mut wiring = app.indicator_wiring();
    for call in wiring.service_indicator_requests() {
        _ = app.as_window().invoke(call);
    }
}

/// The gateway's frame work, lent the window, when it has any.
pub(super) fn service_gateway(app: &mut QuantickApp, ctx: &egui::Context) {
    super::control_host::lend_gateway(app, |access, desk| {
        if access.needs_frame_service() {
            access.begin_frame(desk.as_window(), &|| ctx.request_repaint());
        }
    });
}

/// The health line, from the counters over the bound workspace.
pub(super) fn emit_summary(app: &mut QuantickApp, now: Instant, ctx: &egui::Context) {
    let surface = app.chrome.surface.as_ref();
    let window = super::window_health::WindowReads { ctx, surface };
    let runtime = app.runtime.bound_mut(&app.presentation.binding);
    (app.health).maybe_emit_summary(now, &window, runtime);
}

pub(super) fn window_housekeeping(app: &mut QuantickApp, now: Instant, ctx: &egui::Context) {
    emit_summary(app, now, ctx);
    maintain_workspace(app, ctx);
}

/// Keep the window size, flush a popup the trader just re-parked, and
/// take the exit save on the closing frame; scalar work unless one is due.
pub(super) fn maintain_workspace(app: &mut QuantickApp, ctx: &egui::Context) {
    app.commit_desk(DeskWrite::Frame(super::live_desk::frame_facts(ctx)));
}

/// Rail shortcuts (Esc, 1, 2) and the drawing keys.
pub(super) fn handle_market_keys(app: &mut QuantickApp, ctx: &egui::Context, now: Instant) {
    let asking = super::native_windows::question_up(app);
    let surfaces = &mut app.surfaces;
    let mut chrome = app.drawings.with(&mut surfaces.drawing_chrome);
    // The question, painted later this frame, gets every key.
    if asking {
        return chrome.observe_paste_keys(ctx);
    }
    let is_new = |key| super::menu_bar::order_keys::is_new_press(ctx, key);
    surfaces.toolrail.handle_keys(ctx, is_new);
    let alerts_open = surfaces.alerts.is_open();
    let effects = chrome.handle_drawing_keys(
        &mut DrawingAccess::new(&mut app.runtime.tabs),
        &mut surfaces.toolrail,
        &mut *app.audio.alerts,
        ctx,
        now,
        crate::dock::holds_pointer(&surfaces.dock.model_state, ctx, alerts_open),
    );
    let cancel_history = effects.cancel_history;
    super::drawing_controller::apply_effects(effects, &mut surfaces.toast, &mut surfaces.toolrail);
    if cancel_history {
        _ = (app.as_window()).invoke(quantick_control_wire::history::cancel());
    }
}

/// The tail's leftover responses; its popup Reload, journaled as the trader's hand.
pub(super) fn settle_tail(
    app: &mut QuantickApp,
    (unsupported, reload, close): TailOutcome,
) -> Vec<SurfaceResponse> {
    if close {
        _ = hand_calls::window_act(app.as_window(), WindowAct::CloseReplay);
    }
    if let Some(reloaded) = reload {
        (app.owners()).as_hand(|_, to| record_hand_event(to, HandJournal::Reload(&reloaded)));
    }
    unsupported
}

/// What the registered surfaces asked for, in the order it lands.
pub(super) fn apply_late_effects(app: &mut QuantickApp, late: LateEffects) {
    hand_calls::run_all(app.as_window(), late.hand);
    alert_invokes(app, late.alert_invokes);
    if let Some(request) = late.alerts {
        let wiring = app.indicator_wiring();
        super::alerts_runtime::apply_alert_request(wiring, *request);
    }
    for action in late.indicator_actions {
        app.apply_toolbar_action(action);
    }
    if let Some(style) = late.style {
        let _ = app.layers().settings_host().apply_editor_style(style);
    }
    // After the assignment, never before: the log line reports the
    // appearance that is now in force, and the revision it landed on.
    if let Some(request) = late.log_style_change {
        app.layers()
            .settings_host()
            .log_editor_style(request.applied_preset);
    }
    // The audition goes through the one speaker every armed instance
    // shares, and reports a sound that could not be heard exactly as a
    // missed signal would.
    if let Some(cue) = late.test_alert
        && let Some(note) = app.audio.play(&[cue])
    {
        quantick_control_handlers::notify::toast(app.as_window(), note);
    }
    if let Some(request) = late.arm_strategy {
        let tabs = &mut app.runtime.tabs;
        let outcome = tabs.runtime_mut(tabs.active_index()).arm_strategy_instance(
            &mut *app.audio.alerts,
            request.side,
            request.drawing,
            &request.form,
            request.label,
        );
        let outcome = outcome.map_err(ModelError::from);
        app.surfaces.strategy_popup.update(SettleArm(outcome));
    }
    if let Some(request) = late.market {
        apply_palette_intent(app, request);
    }
    if let Some(change) = late.footprint {
        app.layers().apply_footprint_change(change);
    }
    for (tab, side) in late.undo_drawing {
        if let Some(tab) = app.runtime.tabs.by_id_mut(tab) {
            tab.undo_drawing(side);
        }
    }
}

/// Each alert command as the trader's hand, answered to the editor.
fn alert_invokes(app: &mut QuantickApp, invokes: Vec<quantick_control_wire::command::Invoke>) {
    for call in invokes {
        let answer = app.as_window().invoke(call);
        app.surfaces.alerts.settle_call(answer);
    }
}

/// What the replay browser asked for. A folder the trader just pointed it
/// at is written down on the frame they pointed it, not at exit: "it
/// forgot my folder again" must not be one crash away. The same for the
/// tick that decides whether yesterday is on the chart. A transport act
/// runs its call as the trader's hand; opening a file has none.
pub(super) fn settle_replay_browser(
    app: &mut QuantickApp,
    (action, asked): (Option<crate::replay_view::ReplayAction>, Effects),
) {
    use crate::replay_view::ReplayAction::{Call, Close, Control, Open};
    match action {
        Some(Open(request)) => {
            let (tab, config) = app.active_with_config();
            tab.open_replay(config, *request);
        }
        Some(Close) => _ = hand_calls::window_act(app.as_window(), WindowAct::CloseReplay),
        Some(Control(control)) => {
            let call = quantick_control_handlers::replay::by_hand(control);
            _ = app.as_window().invoke(call);
        }
        Some(Call(call)) => hand_calls::run_all(&mut app.as_window(), [call]),
        None => {}
    }
    if let Some(pick) = asked.folder_change {
        app.commit_desk(DeskWrite::ReplayFolder(pick));
    }
    if let Some(enabled) = asked.day_before_change {
        app.commit_desk(DeskWrite::ReplayDayBefore(enabled));
    }
}

/// Everything the drawing rail asked for, in one place: a new rail action
/// is a `tool_rail::Effect` whose arm here calls its headless owner, or the
/// capability when MCP reaches it too, as `hand_calls::flip_rail_magnet` does. A star
/// clicked this frame is on disk this frame: rebuilding the pinned rail
/// after a crash is not a thing anyone should have to do twice.
pub(super) fn settle_drawing_rail(app: &mut QuantickApp, response: SurfaceResponse) {
    let mut pass = Vec::new();
    for effect in response.model_effects {
        if let HostEffect::ToolRail(effects) = effect {
            pass.extend(effects);
        }
    }
    for effect in Effect::settled(pass) {
        let tab = app.runtime.active_tab_mut();
        let drawings = &mut tab.pane_mut(tab.focused_side()).drawings;
        let chrome = &mut app.surfaces.drawing_chrome;
        match effect {
            Effect::SetAllHidden(hidden) => drawings.set_all_hidden(hidden),
            Effect::SetAllLocked(locked) => drawings.set_all_locked(locked),
            Effect::SetManagerOpen(open) => chrome.edit().set_manager_open(open),
            Effect::FavoritesChanged => _ = app.commit_desk(DeskWrite::Favorites),
            Effect::RequestMagnet(on) => hand_calls::flip_rail_magnet(app.as_window(), on),
            Effect::UnknownFavorites(_) => {}
        }
    }
}

/// The dock's effects begin, then the alert manager and the script panel
/// draw: each draws every frame it is open, whichever way the dock pass
/// ended.
pub(super) fn settle_dock(app: &mut QuantickApp, ui: &mut egui::Ui, response: SurfaceResponse) {
    let ctx = &ui.ctx().clone();
    let tabs = &mut app.runtime.tabs;
    let mut begun = begin_paper_panel_effects(tabs, response);
    if let Ok(effects) = begun.as_mut()
        && let Some(press) = effects.route.take()
    {
        // The press for the stop has a named call; the rest are the session's.
        if press == RoutePress::ProtectAgain {
            let call = quantick_control_handlers::trade_position::protect_again();
            hand_calls::run_all(app.as_window(), [call]);
        } else {
            app.runtime.route(&app.config).press(press);
        }
    }
    if begun.as_ref().is_ok_and(|effects| effects.open_alerts) && app.surfaces.alerts.press_bell() {
        hand_calls::run_all(app.as_window(), [quantick_control_wire::alerts::open()]);
    }
    // Single-instance alert manager follows the focused window.
    let is_focused = {
        let windows = app.runtime.tabs.windows();
        windows.presented() == windows.focused()
    };
    if is_focused {
        let asked = super::alerts_runtime::after_dock(&mut app.runtime, &mut app.surfaces, ui);
        alert_invokes(app, asked);
    }
    let asking = super::native_windows::question_up(app);
    let script = (app.chrome.window_menu.tab_workspace.close.script_question()).is_some();
    let panel = &mut app.surfaces.script_editor;
    (panel.view).window_asks(&panel.model_state, ctx, asking, script);
    let manage = app.chrome.window_menu.tab_workspace.manage.as_ref();
    // Manage shows on its own tab alone.
    let shown = app.runtime.tabs.active_id();
    let deleting = manage.is_some_and(|dialog| dialog.tab == shown && dialog.armed.is_some());
    if deleting && panel.model_state.asking() {
        panel.view.give_way(ctx);
    }
    if asking || deleting {
        // One question at a time: the app's own replaces the panel's.
        _ = panel.update(quantick_ui_model::script_editor::Intent::Leave(
            CloseAnswer::Cancel,
        ));
    }
    let asked = super::script_editor_wiring::panel(&mut app.surfaces, &mut app.runtime, ui);
    hand_calls::run_until_refused(app.as_window(), asked);
    let Ok(response) = begun else { return };
    // The strategy editor is a window of the active tab's ticket, drawn
    // whatever the dock is showing and whether it is showing at all: it
    // is opened from the Trading tab but it does not belong to it, and a
    // trader who opens it and then looks at the ledger has not asked for
    // it to close.
    #[cfg(test)]
    paper_panel_steps::record("strategy-editor");
    app.active_tab_mut().paper.draw_strategy_editor(ctx);
    #[cfg(test)]
    paper_panel_steps::record("strategy-editor-settled");
    let runtime = &mut app.runtime;
    let close = finish_paper_panel_effects(&mut runtime.tabs, &mut runtime.workspace, response);
    if close {
        _ = hand_calls::window_act(app.as_window(), WindowAct::CloseReplay);
    }
    let runtime = &mut app.runtime;
    #[cfg(test)]
    paper_panel_steps::record("trades-picker-poll");
    runtime.paper_settings().poll_trades_dir_picker();
    #[cfg(test)]
    paper_panel_steps::record("bundle-picker-poll");
    app.workspace_bundle_adapter().poll_picker();
}

/// Floating drawing controls are registered after the opaque central
/// canvas so they stay in front of the chart. That is why the drawing
/// chrome is the one surface `Surfaces::draw_all` does not draw: it is
/// anchored *to* the chart rather than floating over the window, so it is
/// commanded by name from the frame instead.
pub(super) fn drawing_chrome(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    now: Instant,
    begin_text_edit: bool,
) {
    let surfaces = &mut app.surfaces;
    let open = surfaces.alerts.is_editing();
    surfaces
        .drawing_chrome
        .edit()
        .frame_facts(begin_text_edit, open);
    let mut drawings = app.drawings.with(&mut surfaces.drawing_chrome);
    let ask = drawings.draw_drawing_chrome(
        ctx,
        &DrawingReadAccess::new(&app.runtime.tabs),
        &surfaces.toolrail,
        &app.runtime.alerts.core.book,
    );
    resolve_drawing_response(app, ask, now);
}

/// Every alarm raised this tick sounds, and the script alarms among them
/// are journaled as the trader's hand.
pub(super) fn play_alerts(app: &mut QuantickApp) {
    super::alerts_runtime::drop_deleted_drawing_alerts(app);
    let surfaces = &mut app.surfaces;
    let (toast, popup) = (&mut surfaces.toast, &mut surfaces.agent_popup);
    let (alerts, tabs) = (&mut app.runtime.alerts, &mut app.runtime.tabs);
    let frame = alerts.deliver(tabs, &mut app.audio);
    super::alerts_runtime::notify(toast, popup, frame.notices);
    let scripts = frame.scripts;
    if !scripts.is_empty() {
        let scripts = HandJournal::ScriptAlarms(&scripts);
        (app.owners()).as_hand(|_, to| record_hand_event(to, scripts));
    }
}

#[cfg(any(feature = "harness", test))]
pub(super) fn take_scenario_mark(app: &mut QuantickApp) {
    let note = app.control.scenarios.take_mark();
    if let Some(note) = note {
        hand_calls::take_mark(app.as_window(), (!note.is_empty()).then_some(note));
    }
}

pub(super) fn apply_palette_intent(app: &mut QuantickApp, intent: PaletteIntent) {
    let outcome = hand_calls::market_palette(app.as_window(), intent);
    let surfaces = &mut app.surfaces;
    let (palette, toast) = (&mut surfaces.market_palette, &mut surfaces.toast);
    quantick_ui_model::market_palette::apply_palette_intent(
        outcome,
        |intent| {
            palette.update(intent);
        },
        |note| crate::surfaces::toast::note(toast, note, instant_now()),
    );
}

pub(super) fn apply_feed_switch(app: &mut QuantickApp) {
    let settled = settle_auto_rolls(app.as_window());
    if !settled.is_empty() {
        (app.owners()).as_hand(|_, to| settled.journal(to));
    }
    quantick_ui_model::frame_settlement::apply_feed_switch(app);
}

#[cfg(test)]
pub(super) fn settle_paper_response_test(
    app: &mut QuantickApp,
    response: crate::surfaces::SurfaceResponse,
) -> Result<(), Box<crate::surfaces::SurfaceResponse>> {
    let tabs = &mut app.runtime.tabs;
    let paper = begin_paper_panel_effects(tabs, response)?;
    let close = finish_paper_panel_effects(tabs, &mut app.runtime.workspace, paper);
    if close {
        _ = hand_calls::window_act(app.as_window(), WindowAct::CloseReplay);
    }
    Ok(())
}

impl quantick_ui_model::frame_settlement::IndicatorUpkeep for QuantickApp {
    type View = egui::Context;
    fn reload_scripts(&mut self) {
        let runtime = &mut self.runtime;
        let (panes, store) = (
            &mut Tabs(&mut runtime.tabs),
            runtime.workspace.files.layouts(),
        );
        let reload = quantick_ui_model::script_reload::reload_changed;
        reload(&mut runtime.indicators, panes, store, instant_now());
    }
    fn apply_pending_indicator_state(&mut self) {
        self.layout_adapter().apply_pending_indicator_state();
    }
    fn maintain_layers(&mut self, ctx: &egui::Context) {
        let pointer_down = ctx.input(|input| input.pointer.any_down());
        self.layers().maintain(pointer_down);
    }
}

impl quantick_ui_model::frame_settlement::Host for QuantickApp {
    fn switch_market(&mut self) -> bool {
        let (tab, config) = self.active_with_config();
        tab.maybe_switch_feed(config).selection_changed()
    }
    fn apply_spec(&mut self) {
        self.active_tab_mut().apply_spec_changes();
    }
    fn follow_market(&mut self) {
        self.layout_adapter().follow_market_changes(instant_now());
    }
    fn open_tabs(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn pending_layout(&mut self, index: usize) {
        let id = self.runtime.tabs.id_at(index);
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.apply_pending_layout(id, &self.config, &self.runtime.style, &mut self.pane_ids);
    }
    fn maintain_layouts(&mut self) {
        self.layout_adapter().maintain_layouts();
    }
    fn maintain_workspaces(&mut self) {
        self.owners().maintain();
    }
}
