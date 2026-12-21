//! The window side of the toolbar (§6).
//!
//! [`crate::toolbar`] owns the grouping and the overflow rule and returns
//! a [`crate::toolbar::ToolbarAction`]; these three methods build the model
//! it draws from and carry out what it asked. The split is the port: the
//! toolbar module never touches `QuantickApp`, and this file never decides
//! what a toolbar looks like.

use eframe::egui;
use quantick_paper::route::RoutePress;
use quantick_session::paper::TradeCommand;
use quantick_shell_runtime::hand_calls;

use crate::surfaces::toast::note;
use crate::toolbar::{self, ToolbarAction};
use quantick_control_wire::local_invoke::ActionOrigin::Human;
use quantick_shell_runtime::{
    indicator_ops::{HandIndicator as Hand, toolbar_act},
    metrics::instant_now,
};

use crate::app::{GatewayPort, QuantickApp};

// A failed recut still owns older prints after venue paging is exhausted.
// The history button retries those retained pages through its ordinary action.
fn toolbar_caps(
    tab: &crate::shell::Tab,
    config: &quantick_stores::config::AppConfig,
) -> quantick_stores::config::FeedCapabilities {
    let mut caps = tab.capabilities(config);
    caps.history_paging |= tab.panes().any(|(pane, _)| pane.history_failed());
    caps
}

/// Build the toolbar's model from the app's state, draw it, and carry
/// out whatever it asked (§6 — the toolbar module owns grouping and the
/// overflow rule; this method owns the side effects).
pub(in crate::app) fn draw(app: &mut QuantickApp, ui: &mut egui::Ui) {
    let ctx = &ui.ctx().clone();
    let chip = app.config.venue_chip(&app.active_tab().core.feed_id);
    let feed = &app.active_tab().link;
    let replay = feed.replay.as_ref().map(|link| toolbar::ReplaySource {
        label: link.label(),
        hover: format!(
            "Replaying {}\nSide source: {}",
            link.session.path.display(),
            link.session
                .header
                .side_source
                .as_deref()
                .unwrap_or("not recorded"),
        ),
    });
    let capabilities = toolbar_caps(app.active_tab(), &app.config);
    let candles_held = app.active_tab().core.session.venue_candles_held();
    let older_candles = app.active_tab().older_candles(capabilities);
    let dock_visible = app.surfaces.dock.visible();
    // The History button names this tab's target and run.
    let history = toolbar::HistoryButton {
        main: app.active_tab().core.session.main_history_reach(),
        status: app.active_tab().core.session.history_status(),
        tz: app.runtime.tz,
    };

    let capsule = crate::app::chrome::capsule::snapshot(app, ctx);

    let deal_recording = app.active_tab().deal_recording_view();
    #[cfg(any(feature = "scenario-harness", test))]
    let deal_recording_menu =
        deal_recording.is_some() && app.chrome.harness.take_deal_recording_menu();
    #[cfg(not(any(feature = "scenario-harness", test)))]
    let deal_recording_menu = false;
    #[cfg(any(feature = "scenario-harness", test))]
    if app.chrome.harness.take_bars_menu() {
        let popup = crate::pane_header::menu_id(app.focused_pane().id);
        egui::Popup::open_id(ctx, popup);
    }
    #[cfg(any(feature = "scenario-harness", test))]
    super::discipline_window::harness(app, ctx);
    let scope = app.runtime.tabs.windows().presented().0;
    app.surfaces
        .retain_slot_scopes(quantick_ui_model::Slot::Toolbar, |scope| {
            app.runtime
                .tabs
                .windows()
                .window(quantick_workspace::arrangement::windows::WindowId(scope))
                .is_some()
        });
    let notice = app.runtime.broker.sheet().map(|sheet| sheet.notice.clone());
    let tab = app.active_tab();
    let snapshot = quantick_ui_model::chrome_toolbar::Snapshot {
        capsule: capsule.clone(),
        market: (chip, tab.core.chip_label().to_owned()),
        replay,
        deal_recording,
        focused_bars: tab.focused_pane().spec.spec(),
        history,
        history_candles: candles_held,
        older_candles,
        capabilities,
        dock_visible,
        paper: tab
            .paper
            .trade_bar(&ctx.format_shortcut(&crate::app::menu_bar::PAPER_REVERSE_SHORTCUT))
            .with_notice(notice),
        discipline: quantick_ui_model::discipline::DayView::of_account(tab.paper.account()),
    };
    app.surfaces.update_scoped(
        scope,
        crate::surfaces::HostIntent::ChromeToolbar(Box::new(
            quantick_ui_model::chrome_toolbar::Intent::Refresh(Box::new(snapshot)),
        )),
    );
    app.surfaces.chrome_toolbar.scoped(scope).1.recording_menu = deal_recording_menu;
    app.surfaces.chrome_toolbar.scoped(scope).1.popovers =
        Some(app.surfaces.canvas_popovers.model_state.projection());
    let response = app.surfaces.draw_slot_scoped(
        scope,
        quantick_ui_model::Slot::Toolbar,
        &mut crate::surfaces::ViewContext { ctx, ui: Some(ui) },
    );
    let view = app.surfaces.chrome_toolbar.scoped(scope).1;
    app.chrome.history_menu_rect = view.history;
    let (capsule_rects, toolbar_door) = (view.capsule, view.door);
    let mut actions = Vec::new();
    for effect in response.model_effects {
        if let quantick_ui_model::HostEffect::ChromeToolbar(effects) = effect {
            for effect in effects.0 {
                use quantick_ui_model::chrome_toolbar::Effect;
                match effect {
                    Effect::Action(ToolbarAction::ToggleLayoutPopover) => {
                        app.surfaces
                            .canvas_popovers
                            .update(quantick_ui_model::canvas_popovers::Intent::ToggleLayout);
                    }
                    Effect::Action(ToolbarAction::ToggleAddMenu) => {
                        app.surfaces
                            .canvas_popovers
                            .update(quantick_ui_model::canvas_popovers::Intent::ToggleAdd);
                    }
                    Effect::Action(action) => actions.push(action),
                }
            }
        }
    }
    let settle = crate::app::chrome::capsule::settle;
    for action in settle(app, ctx, &capsule, capsule_rects, toolbar_door, actions) {
        app.apply_toolbar_action(action);
    }
    super::discipline_window::settle(app, ctx);
}

impl QuantickApp {
    /// One trade, sent to the active tab's desk as every surface sends it.
    pub(in crate::app) fn trade(&mut self, command: TradeCommand) {
        self.active_tab_mut().paper.send(command);
    }

    /// One toolbar side effect, run as the menu and the control call run it.
    pub(in crate::app) fn apply_toolbar_action(&mut self, action: ToolbarAction) {
        if let Some(command) = action.trade_command() {
            return self.trade(command);
        }
        if quantick_shell_runtime::hand_calls::toolbar(self.as_window(), action) {
            return;
        }
        match action {
            ToolbarAction::DealRecording(action) => deal_recording(self, action),
            ToolbarAction::OpenAccountList => {
                self.surfaces.dock.open_tab(crate::dock::DockTab::Trading);
                self.runtime.route(&self.config).press(RoutePress::OpenList);
            }
            // Every indicator command lands on the focused pane (§11), which
            // is the flow pane whenever the canvas is not split.
            ToolbarAction::AddNative(_)
            | ToolbarAction::ToggleIndicatorHidden(_)
            | ToolbarAction::RemoveIndicator(_) => self.indicator_by_hand(&action),
            ToolbarAction::AddScriptIndicator(index) => {
                self.indicator_wiring().add_library_script_at(index);
            }
            // Ran above, or a menu toggle the toolbar's draw carries out.
            _ => {}
        }
    }

    /// One indicator act as the trader's hand: the agent's call, a refusal
    /// toasted, or the edit no call expresses. A hand add then unfolds a folded
    /// legend, so the row does not land inside the puck; unfolding hides
    /// nothing. Here, on the trader's path, not in the call the agent travels
    /// nor in `ChartPane::add_indicator`, where every restore would unfold it.
    fn indicator_by_hand(&mut self, action: &ToolbarAction) {
        let call = match toolbar_act(&mut self.runtime, action) {
            Some(Hand::Call(call)) => call,
            Some(Hand::Edit(edit)) => return self.indicator_wiring().apply_indicator_edit(edit),
            None => return,
        };
        match self.control_action(call.id, call.version, Human, call.input) {
            Err(refused) => note(&mut self.surfaces.toast, refused.message, instant_now()),
            Ok(_) if matches!(action, ToolbarAction::AddNative(_)) => {
                self.focused_pane_mut().legend_collapsed = false;
            }
            Ok(_) => {}
        }
    }
}

/// The recording's Start and Stop run their call; the rest stays on the owner.
fn deal_recording(app: &mut QuantickApp, action: quantick_replay::recorder::DealRecordingAction) {
    if !hand_calls::deal_recording(app.as_window(), action) {
        app.workspace_calls().bound().apply_deal_recording(action);
    }
}
