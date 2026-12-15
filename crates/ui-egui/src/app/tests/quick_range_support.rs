//! Shared drivers for the secondary-button quick-range tests.

use super::*;

pub(super) fn secondary_button(position: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

pub(super) fn drag_quick_range(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    start: egui::Pos2,
    end: egui::Pos2,
) {
    run_frame_with_events(
        app,
        ctx,
        vec![
            egui::Event::PointerMoved(start),
            secondary_button(start, true),
        ],
    );
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(end)]);
    run_frame_with_events(
        app,
        ctx,
        vec![egui::Event::PointerMoved(end), secondary_button(end, false)],
    );
}

pub(super) fn quick_range_action(
    app: &QuantickApp,
    action: crate::surfaces::drawing_chrome::QuickRangeAction,
) -> crate::surfaces::drawing_chrome::QuickRangeControl {
    app.chrome_reads()
        .quick_range_actions()
        .expect("the quick-range actions are visible")
        .into_iter()
        .find(|control| control.action == action)
        .expect("the requested quick-range action is present")
}

pub(super) fn click_quick_range_action(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    action: crate::surfaces::drawing_chrome::QuickRangeAction,
) {
    // The floating area's hit rectangle is learned from the frame that first
    // paints the expanded three-button bar. Let egui carry that geometry into
    // input before pressing a button outside the original one-button width.
    run_frame(app, ctx);
    let pressed_at = quick_range_action(app, action).rect.center();
    run_frame_with_events(
        app,
        ctx,
        vec![
            egui::Event::PointerMoved(pressed_at),
            pointer_button(pressed_at, true),
        ],
    );
    let released_at = quick_range_action(app, action).rect.center();
    run_frame_with_events(
        app,
        ctx,
        vec![
            egui::Event::PointerMoved(released_at),
            pointer_button(released_at, false),
        ],
    );
}

/// Where a secondary drag starts and ends on the flow pane: bar 80.5 and bar
/// 160.5, above and below the chart's middle.
pub(super) fn quick_range_ends(app: &QuantickApp) -> (egui::Rect, egui::Pos2, egui::Pos2) {
    let pane = &app.active_tab().flow_pane;
    let chart = pane
        .frame
        .chart_area
        .expect("the first frame laid out the chart")
        .egui();
    let history_right = pane.frame.candles_right.unwrap_or(chart.right());
    let x_at = |bar: f32| {
        pane.model
            .viewport
            .x_at_bar_position(bar, history_right, pane.slots())
    };
    (
        chart,
        egui::pos2(x_at(80.5), chart.center().y + 55.0),
        egui::pos2(x_at(160.5), chart.center().y - 55.0),
    )
}
