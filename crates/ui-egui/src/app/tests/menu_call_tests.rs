//! A menu command with a named call and that call leave the window the same:
//! both reach the owner through the port the call's handler takes.
use super::*;
use quantick_control_wire::orderflow_settings::open_by_hand;

use super::super::menu_bar::MenuCommand::Invoke;
use super::super::menu_bar::{MenuCommand, MenuCommand::Ui, apply_menu_command_on};
use quantick_control_wire::alerts::open as open_alerts;
use quantick_control_wire::local_invoke::ActionOrigin;
use quantick_control_wire::settings_sections::{DeskAct, SettingsSection};
use quantick_session::paper::TradeCommand;
use quantick_ui_model::command::UiCommand;
use serde_json::{Value, json};

/// What a case reads back once the click or the call has run.
type Reading = fn(&mut QuantickApp) -> String;

fn layout(app: &mut QuantickApp) -> String {
    format!("{:?}", app.active_tab().canvas.layout)
}

fn strip(app: &mut QuantickApp) -> String {
    format!("{:?}", app.runtime.layout_state().layouts().layouts().len())
}

fn context_order(app: &mut QuantickApp) -> String {
    let panes = app.active_tab().panes().map(|(pane, _)| pane.id);
    format!("{:?}", panes.collect::<Vec<_>>())
}

fn settings(app: &mut QuantickApp) -> String {
    format!("{:?}", app.surfaces.settings_window.model_state.shown())
}

fn alerts(app: &mut QuantickApp) -> String {
    format!("{:?}", app.surfaces.alerts.is_open())
}

fn flow_panel(app: &mut QuantickApp) -> String {
    format!("{:?}", app.active_tab().tape().settings_panel.is_open())
}

fn position(app: &mut QuantickApp) -> String {
    format!("{:?}", app.active_tab().paper.is_flat())
}

fn layer(app: &mut QuantickApp) -> String {
    let pane = app.focused_pane();
    format!(
        "{:?}",
        pane.layer_visible(ChartLayer::Footprint, &app.runtime.style)
    )
}

/// One case: the menu command, its call, the call's input, the reading.
type Case = (MenuCommand, &'static str, Value, Reading);

/// Each mapped command next to its call: the click on one window, the call
/// on a twin, the same reading on both, and a reading that moved. A `null`
/// `tab_id` or `pane_id` in a case's input is filled with the active tab and
/// its focused pane.
#[test]
fn a_menu_call_and_its_named_call_leave_the_same_window() {
    let preset = &crate::canvas_layout::LAYOUT_PRESETS[2];
    let section = quantick_stores::ui_state::PanelSection::L2;
    let cases: [Case; 8] = [
        (Invoke(open_alerts()), "alerts.open", json!({}), alerts),
        (
            Invoke(quantick_control_wire::workspace::apply_preset(preset.id)),
            "layout.preset.apply",
            json!({ "preset_id": preset.id }),
            layout,
        ),
        (
            MenuCommand::Strip(crate::layout_strip::StripAction::Create),
            "layout.tab.create",
            json!({}),
            strip,
        ),
        (
            Invoke(quantick_control_wire::workspace::move_chart(1, 0)),
            "layout.pane.move",
            json!({ "from": "1", "to": "0" }),
            context_order,
        ),
        // The desk door; its pickers would raise a native dialog.
        (
            MenuCommand::Desk(DeskAct::OpenSettings(SettingsSection::Display)),
            "settings.open",
            json!({ "section": SettingsSection::Display }),
            settings,
        ),
        (
            MenuCommand::Invoke(open_by_hand(test_app().0.runtime.tabs.active_id(), section)),
            "orderflow.settings.open",
            json!({ "tab_id": null, "section": section }),
            flow_panel,
        ),
        (
            Ui(UiCommand::Trade(TradeCommand::Market {
                side: quantick_engine::Side::Buy,
            })),
            "trade.order.place",
            json!({ "side": "buy", "kind": "market", "quantity": "1" }),
            position,
        ),
        (
            MenuCommand::ToggleLayer(ChartLayer::Footprint),
            "layers.visibility.set",
            json!({ "tab_id": null, "pane_id": null, "layer_id": ChartLayer::Footprint.id(), "visible": false }),
            layer,
        ),
    ];
    let ctx = egui::Context::default();
    for (ask, capability, mut input, read) in cases {
        let (mut clicked, _, _, _) = test_app();
        let (mut called, _, _, _) = test_app();
        for app in [&mut clicked, &mut called] {
            // Two context charts beside the flow pane, so a move has room.
            quantick_session::tab::layout::pick(
                app.active_tab_mut(),
                &crate::canvas_layout::LAYOUT_PRESETS[3],
            );
            // One print, so a market entry has a mark to fill at.
            let print = quantick_engine::Trade {
                agg_id: 1,
                timestamp_ms: 1_700_000_000_000,
                price: rust_decimal::Decimal::ONE_HUNDRED,
                quantity: rust_decimal::Decimal::ONE,
                side: quantick_engine::Side::Buy,
            };
            app.active_tab_mut()
                .ingest_live_trade_at(&print, print.timestamp_ms);
            run_frame(app, &ctx);
        }
        let before = read(&mut clicked);
        apply_menu_command_on(&mut clicked, &ctx, ask);
        if input.get("tab_id").is_some() {
            input["tab_id"] = json!(called.runtime.tabs.active_id().to_string());
        }
        if input.get("pane_id").is_some() {
            input["pane_id"] = json!(called.focused_pane().id.to_string());
        }
        called
            .control_action(capability, 1, ActionOrigin::Human, input)
            .unwrap_or_else(|error| panic!("{capability}: {error:?}"));
        for app in [&mut clicked, &mut called] {
            run_frame(app, &ctx);
        }
        let after = read(&mut clicked);
        assert_ne!(before, after, "{capability}: the click changed nothing");
        assert_eq!(
            after,
            read(&mut called),
            "{capability}: click and call differ"
        );
    }
}

/// The dock's bell toasts a refused `alerts.open` as the menu row does.
#[test]
fn the_bell_toasts_a_refused_open_as_the_menu_row_does() {
    use crate::surfaces::{HostEffect::PaperPanel, PaperPanelEffects, SurfaceResponse};
    let (mut app, _, _, _) = test_app();
    app.gateway_slot().take();
    let bell = PaperPanelEffects {
        open_alerts: true,
        ..Default::default()
    };
    let mut asked = Some(SurfaceResponse::effect_if(true, PaperPanel(bell)));
    let dock = |ui: &mut egui::Ui| app.settle_dock(ui, asked.take().unwrap());
    let mut pass = egui::Context::default().run_ui(Default::default(), dock);
    pass.textures_delta.clear();
    let note = Some("control access is not installed");
    assert_eq!(app.surfaces.toast.model_state.message(), note);
}
