//! Paint and input for the canvas; decisions are made by its lent owners.
use super::workspace_calls::WorkspaceCalls;
use super::{GatewayPort, QuantickApp};
use crate::indicator_legend::LegendAction;
use crate::shell::canvas::CanvasLines;
use eframe::egui;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::pane_style::StyleTarget;
use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_control_handlers::canvas::by_hand;
use quantick_control_wire::{command::Invoke, indicator_guide};
use quantick_shell_runtime::hand_calls::{self as hand, Hand as _};
use quantick_shell_runtime::layer_wiring::LayerWiring;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_ui_model::command::{flow_settings_call, of_pane_ask};
use quantick_workspace::canvas::{
    CanvasCommand, WidgetSpec, add_menu, drop_act, lifted, slot_seat, window_act,
};
use quantick_workspace::canvas_layout::recipe_canvas;

/// Over the panes and their layout strips: the canvas's `lines`, then what
/// this frame's hand asked for.
pub(super) fn finish_canvas(app: &mut QuantickApp, ui: &egui::Ui, lines: Option<CanvasLines>) {
    if let Some(lines) = lines {
        let id = app.runtime.tabs.active_id();
        let tab = (app.runtime.bound_mut(&app.presentation.binding)).active_tab_mut();
        crate::shell::canvas::draw_canvas_lines(tab, id, ui, &lines, &mut app.surfaces);
    }
    settle_canvas(app, ui.ctx());
}

/// After the canvas drew: carry out what its panes asked the window for, a
/// ⋯ row or a strip's restore, Esc on a maximized chart, and the remove
/// dialog's answer, each as the act its capability takes.
pub(super) fn settle_canvas(app: &mut QuantickApp, ctx: &egui::Context) {
    let calls = settle_pane_asks(app);
    hand::run_all(app.as_window(), calls);
    use quantick_ui_model::remove_chart::Effects;
    let runtime = app.runtime.bound(&app.presentation.binding);
    let scope = runtime.tabs.active_id();
    let surface = &mut app.surfaces.remove_chart;
    surface.retain_scopes(|id| runtime.tabs.position(id).is_some());
    let pending = surface.scoped(scope).0.pending();
    // Esc restores a maximized chart only when nothing else wants the key.
    let canvas = &app.active_tab().canvas;
    let escape = canvas.state.maximized().is_some()
        && pending.is_none()
        && !ctx.egui_wants_keyboard_input()
        && !crate::widgets::confirm_pending(ctx)
        && !crate::popup::escape_held(ctx)
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let at = ctx.input(|input| input.viewport().inner_rect);
    let origin = at.map_or((0.0, 0.0), |at| (at.min.x, at.min.y));
    let area = app.active_tab().canvas.area();
    let at = |at: Option<egui::Pos2>| at.map(|at| (at.x, at.y));
    let pointer = ctx.input(|input| input.pointer.clone());
    let (press, now) = (at(pointer.press_origin()), at(pointer.latest_pos()));
    let tab = app.active_tab_mut();
    let (canvas, floats) = (&tab.canvas, &mut tab.ui.floats);
    (floats.origin, floats.scale) = (origin, ctx.pixels_per_point());
    let (dropped, windows) = (floats.dropped.take(), std::mem::take(&mut floats.windows));
    let lift = lifted(
        &canvas.model.state,
        area,
        tab.ui.menus.lift.take(),
        press,
        now,
    );
    floats.held = floats.held.or(lift);
    let monitor = |rect| crate::floating_panes::monitor_of(rect, ctx.pixels_per_point());
    #[cfg(any(feature = "scenario-harness", test))]
    let hooked = {
        let var = quantick_feed::hooks::captured::var;
        let (open, acts) = quantick_shell_runtime::canvas_hooks::canvas_hooks(
            app.active_tab().canvas.last_canvas.w > 0.0,
            &mut app.chrome.add_menu.hooked,
            || {
                (
                    var("QUANTICK_ADD_MENU").unwrap_or_default(),
                    var("QUANTICK_CANVAS_ACTS").unwrap_or_default(),
                )
            },
        );
        if open {
            app.surfaces
                .canvas_popovers
                .update(quantick_ui_model::canvas_popovers::Intent::SetAddOpen(true));
        }
        acts
    };
    #[cfg(not(any(feature = "scenario-harness", test)))]
    let hooked = Vec::new();
    let mut acts: Vec<_> = (windows.into_iter())
        .filter_map(|(slot, events)| window_act(slot, (events.moved, events.closed)))
        .collect();
    acts.extend(dropped.map(|(slot, outcome)| drop_act(slot, outcome, origin, monitor)));
    let opens = std::mem::take(&mut app.active_tab_mut().ui.menus.opens);
    let restore = |slot| CanvasCommand::Restore { slot };
    acts.extend(opens.into_iter().map(restore));
    for act in acts.into_iter().chain(hooked) {
        if let Err(error) = app.as_window().invoke(by_hand(act)) {
            tracing::warn!(error = %error.message, "the canvas act was refused");
        }
    }
    #[cfg(any(feature = "scenario-harness", test))]
    {
        let tab = app.active_tab_mut();
        tab.ui.hold_from_hook(&tab.canvas);
    }
    if !app.surfaces.remove_chart.scoped(scope).0.has_pick() && pending.is_none() && !escape {
        return;
    }
    let book = app.runtime.workspace.files.book();
    let saved = (book.saved_recipe(app.runtime.tabs.active_id())).map(recipe_canvas);
    let (name, autosave) = (
        book.tab_row(app.runtime.tabs.active_id()).0,
        book.autosave(),
    );
    let surface = &mut app.surfaces.remove_chart;
    let runtime = app.runtime.bound_mut(&app.presentation.binding);
    let tab = runtime.active_tab_mut();
    let (canvas, ui) = (&mut tab.canvas, &mut tab.ui);
    let mut act = None;
    if surface.supports_pass(quantick_ui_model::Slot::Overlay) {
        surface.with_scoped_updates(
            scope,
            |response| {
                for effect in response.model_effects {
                    if let crate::surfaces::HostEffect::RemoveChart(Effects::Act(value)) = effect {
                        act = value;
                    }
                }
            },
            |_, session| {
                if let Some(intent) = session.state().observe(
                    escape,
                    &canvas.state,
                    saved.as_ref(),
                    (&name, autosave),
                ) {
                    session.update(intent);
                }
                let Some((slot, prompt)) = session.state().open() else {
                    return;
                };
                let side = match slot_seat(&canvas.model.state, &mut canvas.model.seats, slot) {
                    Some(Some(seat)) => crate::pane::PaneSide::Time(seat),
                    _ => crate::pane::PaneSide::Flow,
                };
                let doomed = ui.drawn_bands.iter().find(|(drawn, _)| *drawn == side);
                let doomed = doomed.map_or(egui::Rect::NOTHING, |(_, rect)| *rect);
                if let Some(intent) =
                    crate::surfaces::remove_chart::draw(ctx, prompt, doomed, &mut ui.menus)
                {
                    session.update(intent);
                }
            },
        );
    }
    if let Some(error) = act.and_then(|act| app.as_window().invoke(by_hand(act)).err()) {
        tracing::warn!(error = %error.message, "the chart menu's act was refused");
    }
}

/// The one drain of the active tab's pane asks, in the frame that raised
/// them. An act that means the focused pane is taken only from that pane;
/// every other ask keeps the side that asked. Answers the guide switches
/// and order-flow panel asks as the calls the window invokes through its
/// gateway.
pub(super) fn settle_pane_asks(app: &mut impl GatewayPort) -> Vec<Invoke> {
    let calls = app.workspace_calls().bound();
    let (tab_id, tab) = (
        calls.runtime.tabs.active_id(),
        calls.runtime.active_tab_mut(),
    );
    let focused = tab.focused_side();
    let open = tab.tape().settings_panel.is_open();
    let asks: Vec<_> = tab
        .panes_with_sides_mut()
        .flat_map(|(p, s)| p.model.take_asks().into_iter().map(move |a| (s, p.id, a)))
        .collect();
    let mut invokes = Vec::new();
    let flow = (tab_id, tab.flow_pane.id);
    let view = tab.tape().cached_config().live_lane.view();
    tab.ui.flow_page_asked |= (asks.iter()).any(|(.., ask)| matches!(ask, PaneAsk::LayerTab(_)));
    let pressed = std::mem::take(&mut tab.ui.flow_page_acts);
    invokes.extend(pressed.into_iter().flat_map(|act| act.calls(flow, view)));
    for pane in tab.panes_mut() {
        invokes.extend(hand::layer_calls((tab_id, pane.id), &mut pane.menu_layers));
    }
    for (side, pane_id, ask) in asks {
        if let Some(act) = of_pane_ask(ask, side == focused) {
            _ = hand::window_act(app.as_window(), act);
            continue;
        }
        invokes.extend(flow_settings_call(ask, tab_id, open));
        let mut calls = app.workspace_calls().bound();
        match ask {
            PaneAsk::IndicatorSettings(slot) => calls.wiring().apply_indicator_legend_action(
                tab_id,
                side,
                LegendAction::OpenSettings(SlotId(slot)),
            ),
            PaneAsk::HideIndicator(slot) => calls.wiring().apply_indicator_legend_action(
                tab_id,
                side,
                LegendAction::ToggleHidden(SlotId(slot)),
            ),
            PaneAsk::IndicatorPicker => calls.wiring().open_indicator_picker_on(side),
            PaneAsk::IndicatorGuide { slot, enabled } => {
                invokes.push(indicator_guide::set(tab_id, pane_id, slot, enabled));
            }
            PaneAsk::FootprintSettings => layers(&mut calls)
                .settings_host()
                .open_target_settings(ChartSettingsTab::Footprint, None),
            PaneAsk::ChartSettings => layers(&mut calls).settings_host().open_target_settings(
                ChartSettingsTab::Candles,
                Some(StyleTarget { tab_id, pane_id }),
            ),
            // Always an act or a call, above.
            PaneAsk::Discipline | PaneAsk::LayerTab(_) | PaneAsk::ToggleFlowSettings => {}
        }
    }
    invokes.append(&mut app.workspace_calls().bound().runtime.indicators.hand_calls);
    invokes
}

/// The order-flow panel's key: the gear's click, wherever focus sits. With no
/// flow pane shown it is silent, where the call refuses.
pub(super) fn toggle_flow_settings(app: &mut QuantickApp) {
    let (id, tab) = (app.runtime.tabs.active_id(), app.active_tab());
    if crate::orderflow_panel::flow_pane_shown(tab) {
        let open = tab.tape().settings_panel.is_open();
        let call = flow_settings_call(PaneAsk::ToggleFlowSettings, id, open);
        hand::run_all(app.as_window(), call);
    }
}

/// The chart-layer owner, reborrowed from calls the drain keeps.
fn layers<'a>(calls: &'a mut WorkspaceCalls<'_>) -> LayerWiring<'a, crate::shell::EguiShell> {
    LayerWiring::of(
        calls.runtime,
        &mut calls.surfaces.chart_settings.model_state,
    )
}

/// The + menu: hang it from the + with the rows the canvas can take now,
/// and add what was picked through `canvas.widget.add`.
pub(super) fn add_from_menu(app: &mut QuantickApp, ctx: &egui::Context) {
    let capabilities = app.active_tab().capabilities(&app.config);
    let serves = |widget: &WidgetSpec| crate::widget_surfaces::serves(widget.id, &capabilities);
    let rows = add_menu(&app.active_tab().canvas.state, serves);
    let mut picked = None;
    app.surfaces.canvas_popovers.with_pass(
        quantick_ui_model::Slot::Toolbar,
        |response| {
            for effect in response.model_effects {
                if let quantick_ui_model::HostEffect::CanvasPopovers(effect) = effect {
                    picked = effect.0.or(picked.take());
                }
            }
        },
        |_, session| crate::add_widget::hang(ctx, &rows, &mut app.chrome.add_menu, session),
    );
    if let Some(Err(error)) = picked.map(|act| app.as_window().invoke(by_hand(act))) {
        tracing::warn!(error = %error.message, "the add menu's widget was refused");
    }
}

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks!["QUANTICK_ADD_MENU", "QUANTICK_CANVAS_ACTS"];
