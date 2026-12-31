//! The window side of the toolbar (§6).
//!
//! [`crate::toolbar`] owns the grouping and the overflow rule and returns
//! a [`crate::toolbar::ToolbarAction`]; these three methods build the model
//! it draws from and carry out what it asked. The split is the port: the
//! toolbar module never touches `QuantickApp`, and this file never decides
//! what a toolbar looks like.

use eframe::egui;
use quantick_paper::route::RoutePress;
use quantick_shell_runtime::deal_recording::show_as_trades;
use quantick_shell_runtime::hand_calls::{self, Hand as _};
use quantick_shell_runtime::indicator_ops::toolbar_act;
use quantick_ui_model::lamps;

use crate::toolbar::{self, ToolbarAction};
use quantick_control_handlers::deal_recording::by_hand as recording_by_hand;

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
    #[cfg(any(feature = "harness", test))]
    let deal_recording_menu =
        deal_recording.is_some() && app.chrome.harness.take_deal_recording_menu();
    #[cfg(not(any(feature = "harness", test)))]
    let deal_recording_menu = false;
    #[cfg(any(feature = "harness", test))]
    if app.chrome.harness.take_bars_menu() {
        let popup = crate::pane_header::menu_id(app.focused_pane().id);
        egui::Popup::open_id(ctx, popup);
    }
    #[cfg(any(feature = "harness", test))]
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
        lamps: lamps::lit(
            tab.paper.account(),
            app.runtime.kill_notice().as_ref(),
            app.runtime
                .plugin_panel
                .lamps(tab.paper.account().lock_at().asset),
        ),
    };
    app.surfaces.update_scoped(
        scope,
        crate::surfaces::HostIntent::ChromeToolbar(Box::new(
            quantick_ui_model::chrome_toolbar::Intent::Refresh(Box::new(snapshot)),
        )),
    );
    app.surfaces.chrome_toolbar.scoped(scope).1.recording_menu = deal_recording_menu;
    app.surfaces.chrome_toolbar.scoped(scope).1.popovers =
        Some(app.surfaces.canvas_popovers.scoped(scope).0.projection());
    let response = app.surfaces.draw_slot_scoped(
        scope,
        quantick_ui_model::Slot::Toolbar,
        &mut crate::surfaces::ViewContext { ctx, ui: Some(ui) },
    );
    let view = app.surfaces.chrome_toolbar.scoped(scope).1;
    app.chrome.history_menu_rect = view.history;
    let (capsule_rects, toolbar_door) = (view.capsule, view.door);
    let lamp = ctx.data_mut(|data| data.remove_temp::<String>(toolbar::lamps::pressed_id()));
    if let Some(plugin) = lamp {
        let (dock, panel) = (&mut app.surfaces.dock, &mut app.runtime.plugin_panel);
        dock.update(panel.press_lamp(&plugin, dock.visible(), dock.tab()));
    }
    let mut actions = Vec::new();
    for effect in response.model_effects {
        if let quantick_ui_model::HostEffect::ChromeToolbar(effects) = effect {
            for action in effects.0 {
                match action {
                    ToolbarAction::ToggleLayoutPopover => {
                        let toggle = quantick_ui_model::canvas_popovers::Intent::ToggleLayout;
                        app.surfaces.canvas_popovers.update_scoped(scope, toggle);
                    }
                    ToolbarAction::ToggleAddMenu => {
                        let toggle = quantick_ui_model::canvas_popovers::Intent::ToggleAdd;
                        app.surfaces.canvas_popovers.update_scoped(scope, toggle);
                    }
                    action => actions.push(action),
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
    /// One toolbar side effect, run as the menu and the control call run it.
    pub(in crate::app) fn apply_toolbar_action(&mut self, action: ToolbarAction) {
        if let Some(call) = action.invoke() {
            let answer = self.as_window().invoke(call);
            // The desk toasts a refused trade itself.
            if action.toasts_refusal() {
                _ = hand_calls::toast_refusal(self.as_window(), answer);
            }
            return;
        }
        match action {
            ToolbarAction::DealRecording(_) | ToolbarAction::ShowAsTrades => rec_act(self, action),
            ToolbarAction::OpenAccountList => {
                self.surfaces.dock.open_tab(crate::dock::DockTab::Trading);
                self.runtime.route(&self.config).press(RoutePress::OpenList);
            }
            // Every indicator command lands on the focused pane (§11), which
            // is the flow pane whenever the canvas is not split. A hand add
            // unfolds a folded legend, so the row does not land inside the
            // puck. Here, not in the call the agent travels nor in
            // `ChartPane::add_indicator`, where every restore would unfold it.
            ToolbarAction::AddNative(_)
            | ToolbarAction::ToggleIndicatorHidden(_)
            | ToolbarAction::RemoveIndicator(_)
            | ToolbarAction::AddScriptIndicator(_) => match toolbar_act(&mut self.runtime, &action)
            {
                Some(Ok(call)) => {
                    let window = self.as_window();
                    let answer = window.invoke(call);
                    let landed = hand_calls::toast_refusal(window, answer).is_some();
                    if landed && matches!(action, ToolbarAction::AddNative(_)) {
                        self.focused_pane_mut().legend_collapsed = false;
                    }
                }
                Some(Err(edit)) => self.indicator_wiring().apply_indicator_edit(edit),
                None => {}
            },
            // `draw` and the capsule's `settle` carry these out before this.
            ToolbarAction::ToggleWindowMenu
            | ToolbarAction::ToggleLayoutPopover
            | ToolbarAction::ToggleAddMenu
            | ToolbarAction::ToggleWorkspaceMenu
            | ToolbarAction::SaveWorkspace
            | ToolbarAction::RevertWorkspace
            | ToolbarAction::UndoRevertWorkspace => {}
            // Ran above, as the call `invoke` names.
            ToolbarAction::SetLayout(_)
            | ToolbarAction::LoadHistory(_)
            | ToolbarAction::CancelHistory
            | ToolbarAction::LoadOlderCandles
            | ToolbarAction::SwitchMarket
            | ToolbarAction::PaperBuy
            | ToolbarAction::PaperSell
            | ToolbarAction::PaperClose
            | ToolbarAction::PaperReverse
            | ToolbarAction::ToggleDock
            | ToolbarAction::OpenIndicatorSettings(_)
            | ToolbarAction::LampAct(_) => {}
        }
    }
}

/// The REC popover's press: Start, Stop and Show as trades run their call; a
/// day and the folder stay on the owner.
fn rec_act(app: &mut QuantickApp, action: ToolbarAction) {
    let act = match action {
        ToolbarAction::DealRecording(act) => recording_by_hand(app.runtime.tabs.active_id(), act),
        _ => Ok(show_as_trades(&app.runtime.tabs)),
    };
    match act {
        Ok(call) => hand_calls::run_all(app.as_window(), [call]),
        Err(action) => app.runtime.active_tab_mut().apply_deal_recording(action),
    }
}
