use crate::panel_test_support::TestPass as _;
mod pane_model_tests;
mod tape_aim_tests;

use super::*;
mod paper_chart_tags_and_bands;
mod paper_fills_and_alarms;
mod paper_sessions_and_journal;

/// One live buy print at `price` on the active tab, numbered by `id`.
pub(super) fn print(app: &mut QuantickApp, id: &mut u64, price: &str) {
    *id += 1;
    let trade = quantick_engine::Trade {
        agg_id: *id,
        timestamp_ms: 1_700_000_000_000 + *id as i64 * 100,
        price: rust_decimal::Decimal::from_str_exact(price).unwrap(),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };

    app.active_tab_mut()
        .ingest_live_trade_at(&trade, trade.timestamp_ms);
}

/// One Tick(50) bar: 49 prints at `open`, the fiftieth at `close`.
pub(super) fn bar(app: &mut QuantickApp, id: &mut u64, open: &str, close: &str) {
    for _ in 0..49 {
        print(app, id, open);
    }
    print(app, id, close);
}

/// A rectangle from `lo` to `hi` on `side`'s pane, across bars 0 to 30.
fn region(
    app: &mut QuantickApp,
    side: pane::PaneSide,
    lo: f64,
    hi: f64,
) -> quantick_drawings::DrawingId {
    let rectangle = drawing_tool(quantick_drawings::RECTANGLE_TOOL_ID);
    let set = &mut app.active_tab_mut().pane_mut(side).drawings;
    set.place(rectangle, quantick_drawings::ChartPoint::at(0.0, lo));
    set.place(rectangle, quantick_drawings::ChartPoint::at(30.0, hi));
    set.items().last().expect("the rectangle was placed").id
}

/// Arms `form` on `drawing` through the same call the dialog makes.
fn arm(
    app: &mut QuantickApp,
    side: pane::PaneSide,
    drawing: quantick_drawings::DrawingId,
    form: &quantick_strategy::presets::StoredPreset,
) {
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            side,
            drawing,
            form,
            "test".to_owned(),
        )
        .expect("the form compiles and the drawing exists");
}

/// A rectangle from `lo` to `hi` on `side`'s pane with `form` armed on it.
fn armed_region(
    app: &mut QuantickApp,
    side: pane::PaneSide,
    lo: f64,
    hi: f64,
    form: &quantick_strategy::presets::StoredPreset,
) -> quantick_drawings::DrawingId {
    let drawing = region(app, side, lo, hi);
    arm(app, side, drawing, form);
    drawing
}

/// The owner of a removed drawing is the pane that holds it, wherever the
/// keyboard focus sits: which side holds a selection is
/// `quantick_drawings::gesture::shared`'s
/// (`the_selection_side_is_the_focused_one_unless_another_holds_it`), so
/// the focus here is on the other pane, the case a slip would break.
fn drawing_owner_cleanup_case(operation: &str) {
    let (mut app, _events, _commands, _book) = test_app();
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    let setup_ctx = egui::Context::default();
    run_frame(&mut app, &setup_ctx);
    run_frame(&mut app, &setup_ctx);
    assert_eq!(app.active_tab().time_panes.len(), 1);
    let drawing = region(&mut app, pane::PaneSide::Flow, 105.0, 115.0);
    if operation == "redo" {
        let drawings = &mut app.active_tab_mut().flow_pane.drawings;
        assert_eq!(drawings.delete_all(), 1);
        assert!(drawings.undo(), "restore before arming the deletion redo");
    }
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    form.window = 3;
    form.min_range = "0".to_owned();
    form.on_break = "retest_limit".to_owned();
    arm(&mut app, pane::PaneSide::Flow, drawing, &form);
    let mut id = 0u64;
    bar(&mut app, &mut id, "110", "109");
    bar(&mut app, &mut id, "109", "108");
    bar(&mut app, &mut id, "108", "104");
    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "the retest limit rests"
    );

    // The other pane has its own drawing and armed instance, but no selection.
    // The owner is Flow even when keyboard focus is on Time(0).
    let other_id = armed_region(&mut app, pane::PaneSide::Time(0), 205.0, 215.0, &form);
    app.active_tab_mut().time_panes[0].drawings.select(None);
    app.active_tab_mut().flow_pane.drawings.select(Some(0));
    app.active_tab_mut().focus = pane::PaneSide::Time(0);
    assert_eq!(app.active_tab().drawing_side(), pane::PaneSide::Flow);
    assert_eq!(app.active_tab().focused_side(), app.active_tab().focus);
    let ctx = egui::Context::default();
    if operation == "delete_all" {
        resolve_drawing_response(
            &mut app,
            crate::surfaces::drawing_chrome::DrawingChromeAsk {
                delete_all: true,
                ..Default::default()
            },
            Instant::now(),
        );
    } else {
        let key = if operation == "undo" {
            egui::Key::Z
        } else {
            egui::Key::Y
        };
        let _ = ctx.test_pass(
            egui::RawInput {
                events: vec![
                    egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
                    key_press_with(key, egui::Modifiers::COMMAND),
                ],
                ..Default::default()
            },
            |ctx| {
                app.drawings
                    .with(&mut app.surfaces.drawing_chrome)
                    .handle_drawing_keys(
                        &mut crate::app::drawing_controller::DrawingAccess::new(
                            &mut app.runtime.tabs,
                        ),
                        &mut app.surfaces.toolrail,
                        &mut *app.audio.alerts,
                        ctx,
                        Instant::now(),
                        false,
                    );
            },
        );
    }
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "owner drawing removed"
    );
    // Same-frame production drain, with no market print or new closed bar.
    app.active_tab_mut().apply_strategy_cleanup();
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "no resting order survives its removed nonfocused drawing"
    );
    assert!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .expect("the pane has held a strategy")
            .is_empty(),
        "owner strategy removed immediately"
    );
    let other = &app.active_tab().time_panes[0];
    assert_eq!(other.drawings.items().len(), 1);
    assert_eq!(other.drawings.items()[0].id, other_id);
    assert!(
        (app.active_tab()
            .anchors_on(crate::pane::PaneSide::Time(0))
            .expect("the pane has held a strategy"))
        .for_drawing(other_id)
        .is_some(),
        "other pane strategy untouched"
    );
}

/// The dotted echo segments `output` painted inside `pane`, as their y.
fn aim_echo_ys(output: &egui::FullOutput, pane: egui::Rect) -> Vec<f32> {
    fn walk(shape: &egui::Shape, pane: egui::Rect, color: egui::Color32, ys: &mut Vec<f32>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, pane, color, ys);
                }
            }
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color
                    && points[0].y == points[1].y
                    && points.iter().all(|point| pane.x_range().contains(point.x)) =>
            {
                ys.push(points[0].y);
            }
            _ => {}
        }
    }
    let color = crate::theme::side_color(quantick_engine::Side::Buy)
        .gamma_multiply(quantick_chart::paper_scene::AIM_ECHO_ALPHA);
    let mut ys = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, pane, color, &mut ys);
    }
    ys
}

/// The buy chips `output` painted in `pane`'s price gutter, the strip
/// right of its plot, as their centre y: the hollow ones (a buy border on
/// the chart's ground, the echo's) or the solid ones (an order's, the aim's).
fn buy_gutter_chip_ys(output: &egui::FullOutput, pane: egui::Rect, hollow: bool) -> Vec<f32> {
    const GUTTER_PX: f32 = 90.0;
    let color = crate::theme::side_color(quantick_engine::Side::Buy);
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(chip)
                if (if hollow {
                    chip.fill == crate::theme::CANVAS && chip.stroke.color == color
                } else {
                    chip.fill == color
                }) && chip.rect.left() >= pane.right()
                    && chip.rect.right() <= pane.right() + GUTTER_PX =>
            {
                Some(chip.rect.center().y)
            }
            _ => None,
        })
        .collect()
}

/// The price at `y` on `side`'s axis, the inverse of `price_y`.
fn price_at_y(app: &QuantickApp, side: PaneSide, y: f32) -> f64 {
    let pane = app.active_tab().pane(side);
    let chart = pane
        .frame
        .chart_area
        .expect("the pane reported its rect")
        .egui();
    let auto = pane.frame.auto_range.expect("the pane fitted a range");
    let (lo, hi) = pane.price_view.resolve(auto);
    PriceScale::from_range(lo, hi, chart.top(), chart.bottom()).price_at(y)
}
