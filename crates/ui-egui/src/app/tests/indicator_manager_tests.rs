use super::*;
use crate::app::tests::update_indicator_settings;
use crate::app::tests::{click_chart, pane_point, settle_indicators, split_app};
use crate::app::{QuantickApp, TabSlot};
use crate::toolbar::ToolbarAction;
use quantick_indicators::InputValue;
use quantick_ui_model::indicator_settings::Intent;

fn dialog_app() -> QuantickApp {
    let (mut app, _commands) = split_app(&egui::Context::default(), 200);
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(&mut app);
    let target = TabSlot {
        workspace: crate::app::WORKSPACE_ID,
        pane: app.active_tab().pane(PaneSide::Time(0)).id,
        tab: app.runtime.tabs.active_id(),
        side: PaneSide::Time(0),
        slot: app.active_tab().pane(PaneSide::Time(0)).indicators.all()[0].slot,
    };
    app.indicator_wiring().apply_indicator_legend_action(
        target.tab,
        target.side,
        crate::indicator_legend::LegendAction::OpenSettings(target.slot),
    );
    let point = pane_point(&app, PaneSide::Flow);
    click_chart(&mut app, &egui::Context::default(), point);
    app
}

#[test]
fn preview_and_discard_keep_the_original_target_and_committed_values() {
    let mut app = dialog_app();
    let target = app
        .surfaces
        .indicator_settings
        .model_state
        .target()
        .unwrap();
    assert_eq!(app.active_tab().focused_side(), PaneSide::Flow);
    let before = app
        .surfaces
        .indicator_settings
        .model_state
        .dialog()
        .unwrap()
        .committed
        .clone();
    let other = app.active_tab().flow_pane.indicators.all()[0]
        .input_values
        .clone();
    update_indicator_settings(
        &mut app,
        Intent::EditInput {
            index: 0,
            value: InputValue::Int(37),
        },
    );
    update_indicator_settings(&mut app, Intent::Preview);
    settle_indicators(&mut app);
    assert_eq!(
        app.active_tab().pane(target.side).indicators.all()[0].input_values[0],
        InputValue::Int(37)
    );
    assert_eq!(
        app.active_tab().flow_pane.indicators.all()[0].input_values,
        other
    );
    assert!(
        app.surfaces
            .indicator_settings
            .model_state
            .dialog()
            .unwrap()
            .previewed
    );
    assert_eq!(
        app.surfaces
            .indicator_settings
            .model_state
            .dialog()
            .unwrap()
            .committed,
        before
    );
    assert!(
        crate::app::tests::pane_set(&app, PaneSide::Flow)[0]
            .inputs
            .is_empty()
    );
    update_indicator_settings(&mut app, Intent::Close);
    settle_indicators(&mut app);
    assert_eq!(
        app.active_tab().pane(target.side).indicators.all()[0].input_values,
        before
    );
    assert_eq!(
        app.active_tab().flow_pane.indicators.all()[0].input_values,
        other
    );
}
