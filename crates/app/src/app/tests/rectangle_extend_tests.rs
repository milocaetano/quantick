//! A rectangle's side zones, driven through the real pointer path: the
//! border line resizes sideways, one click in the band just inside a side
//! runs that side to the chart edge, and a double click inside puts the
//! original size back. Each zone shows its own cursor.

use super::*;

const LEFT: f32 = 500.0;
const RIGHT: f32 = 800.0;
const TOP: f32 = 250.0;
const BOTTOM: f32 = 400.0;
const MID_Y: f32 = (TOP + BOTTOM) / 2.0;
/// Inside a band, past a border's click reach, so it holds for an outline
/// rectangle too.
const BAND_INSET: f32 = 12.0;

#[cfg(test)]
#[test]
fn short_inspector_keeps_compact_alert_action_clear_of_its_body() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    let size = egui::vec2(1000.0, 360.0);
    let parked = egui::pos2(100.0, 150.0);
    app.surfaces
        .drawing_chrome
        .context_bar_mut()
        .set_manual(parked);
    app.surfaces.drawing_chrome.set_inspector_open(true);
    app.surfaces
        .drawing_chrome
        .place_inspector_by_hand(egui::pos2(288.0, 96.0));
    for _ in 0..30 {
        run_frame_at(&mut app, &ctx, size);
    }
    app.surfaces.drawing_chrome.forget_context_bar_rect();
    let output = run_frame_sized(&mut app, &ctx, size, vec![], egui::Modifiers::NONE);
    let inspector = ctx
        .memory(|memory| memory.area_rect(egui::Id::new("drawing_inspector")))
        .unwrap();
    let pane_id = app.active_tab().flow_pane.id;
    let action = ctx
        .memory(|memory| memory.area_rect(egui::Id::new(("drawing_alert", pane_id))))
        .unwrap();
    assert!(painted_text_center(&output, "Create alert").is_some());
    assert!(
        !action.intersects(inspector),
        "action {action:?}, inspector body {inspector:?}"
    );
    assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(action));
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_none(),
        "redundant full bar must yield to the inspector"
    );
    assert_eq!(
        app.surfaces
            .drawing_chrome
            .context_bar_mut()
            .manual_position(),
        Some(parked)
    );
    app.surfaces.drawing_chrome.set_inspector_open(false);
    for _ in 0..3 {
        run_frame_at(&mut app, &ctx, size);
    }
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "full bar returns after closing inspector"
    );
    assert_eq!(
        app.surfaces
            .drawing_chrome
            .context_bar_mut()
            .manual_position(),
        Some(parked)
    );
}

/// A filled rectangle drawn by hand, with egui's click sequence quiet so
/// the next two clicks read as a double, not a triple.
fn drawn_rectangle() -> (QuantickApp, egui::Context, mpsc::Receiver<FeedCommand>) {
    drawn_rectangle_with_fill(40)
}

fn drawn_rectangle_with_fill(
    fill_alpha: u8,
) -> (QuantickApp, egui::Context, mpsc::Receiver<FeedCommand>) {
    let (mut app, commands) = super::bare_canvas::app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    arm_drawing_from_toolbox(&mut app, &ctx, "rectangle");
    drag_chart(
        &mut app,
        &ctx,
        egui::pos2(LEFT, TOP),
        egui::pos2(RIGHT, BOTTOM),
    );
    run_frame(&mut app, &ctx);
    {
        let drawings = &mut app.active_tab_mut().flow_pane.drawings;
        assert_eq!(drawings.items().len(), 1, "the drag placed one rectangle");
        // The interior takes part in the hit-test only while filled.
        drawings.items_mut()[0].style.fill_alpha = fill_alpha;
    }
    wait_out_the_click_sequence(&mut app, &ctx);
    (app, ctx, commands)
}

fn extent(app: &QuantickApp) -> (bool, bool) {
    let payload = app.active_tab().flow_pane.drawings.items()[0]
        .payload
        .as_any()
        .downcast_ref::<drawings::RectanglePayload>()
        .expect("a rectangle carries a rectangle payload");
    (payload.extend_left, payload.extend_right)
}

/// The drawn rectangle's left and right side on screen, wherever the
/// placement snapped its anchors.
fn drawn_sides(app: &QuantickApp) -> (f32, f32) {
    let pane = &app.active_tab().flow_pane;
    let chart = pane
        .frame
        .chart_area
        .expect("the first frame laid out the chart");
    let history_right = pane.frame.candles_right.unwrap_or(chart.right());
    let xs: Vec<f32> = pane.drawings.items()[0]
        .points
        .iter()
        .map(|point| {
            pane.model
                .viewport
                .x_at_bar_position(point.bar, history_right, pane.slots())
        })
        .collect();
    (xs[0].min(xs[1]), xs[0].max(xs[1]))
}

fn click(app: &mut QuantickApp, ctx: &egui::Context, position: egui::Pos2) {
    click_chart(app, ctx, position);
    run_frame(app, ctx);
}

fn double_click(app: &mut QuantickApp, ctx: &egui::Context, position: egui::Pos2) {
    click_chart(app, ctx, position);
    click_chart(app, ctx, position);
    run_frame(app, ctx);
}

fn wait_out_the_click_sequence(app: &mut QuantickApp, ctx: &egui::Context) {
    let quiet = ctx.options(|options| options.input_options.max_double_click_delay) * 2.0;
    let frames = (quiet / f64::from(ctx.input(|input| input.predicted_dt))).ceil() as usize + 2;
    for _ in 0..frames {
        run_frame(app, ctx);
    }
}

fn cursor_at(app: &mut QuantickApp, ctx: &egui::Context, position: egui::Pos2) -> egui::CursorIcon {
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(position)]);
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(position)])
        .platform_output
        .cursor_icon
}

/// One real click in the band just inside a side runs that side to the
/// chart edge, committed as one undo step.
#[test]
fn one_click_in_a_band_extends_that_side() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    let (_, right) = drawn_sides(&app);
    assert_eq!(extent(&app), (false, false));
    let undo_before = app.active_tab().flow_pane.drawings.undo_depth();
    click(&mut app, &ctx, egui::pos2(right - BAND_INSET, MID_Y));
    assert_eq!(extent(&app), (false, true), "the right band");
    assert_eq!(
        app.active_tab().flow_pane.drawings.undo_depth(),
        undo_before + 1,
        "the extension is one undo step"
    );
}

/// A real double click in a band, whose first click extends that side,
/// ends at the original size and stays the drawing's.
#[test]
fn a_double_click_in_a_band_puts_back_the_original_size() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    let (_, right) = drawn_sides(&app);
    double_click(&mut app, &ctx, egui::pos2(right - BAND_INSET, MID_Y));
    assert_eq!(
        extent(&app),
        (false, false),
        "a double click in the band ends at the original size"
    );
    assert!(
        !app.surfaces.chart_settings.model_state.is_open(),
        "a drawing's double click is the drawing's, not the chart settings'"
    );
}

/// Each zone's gesture cursor reaches the OS as its own icon: the border
/// line resizes sideways, the band says a click acts, the inside moves, and
/// a corner, which a press resizes, says so.
#[test]
fn each_zone_shows_its_own_cursor() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    app.active_tab_mut().flow_pane.drawings.select(None);
    run_frame(&mut app, &ctx);
    let (left, right) = drawn_sides(&app);
    let bottom = app.active_tab().flow_pane.drawings.items()[0]
        .points
        .iter()
        .map(|point| price_y(&app, PaneSide::Flow, point.price))
        .fold(f32::NEG_INFINITY, f32::max);
    let corner = egui::pos2(right, bottom);
    let frame = &app.active_tab().flow_pane.frame;
    assert!(
        frame.chart_area.is_some_and(|rect| rect.contains(corner))
            && frame
                .capsules
                .iter()
                .flatten()
                .all(|rect| !rect.contains(corner)),
        "the projected resize corner {corner:?} must be on the chart outside capsules {:?}; placement top was {TOP}",
        frame.capsules
    );
    let mut at = |x: f32, y: f32| cursor_at(&mut app, &ctx, egui::pos2(x, y));
    let zones = [
        at(left, MID_Y),
        at(left + BAND_INSET, MID_Y),
        at((left + right) / 2.0, MID_Y),
        at(corner.x, corner.y),
    ];
    assert_eq!(
        zones,
        [
            egui::CursorIcon::ResizeHorizontal,
            egui::CursorIcon::PointingHand,
            egui::CursorIcon::Move,
            egui::CursorIcon::ResizeNwSe,
        ]
    );
}

/// A band that visibly runs back to the chart's left edge is a region the
/// strategy seat reads as active there too, as `extend_right` is forward.
#[test]
fn extend_left_makes_the_region_active_before_its_left_anchor() {
    let rectangle = drawing_tool("rectangle");
    let mut drawings = drawings::Drawings::default();
    drawings.place(rectangle, drawings::ChartPoint::at(5.0, 100.0));
    drawings.place(rectangle, drawings::ChartPoint::at(8.0, 110.0));
    let id = drawings.items()[0].id;
    let active = |drawings: &drawings::Drawings| {
        crate::pane::strategies::drawing_region(drawings, id, 2)
            .expect("the region is testable")
            .1
    };
    assert!(
        !active(&drawings),
        "before the left anchor the region waits"
    );
    drawings.items_mut()[0]
        .payload
        .as_any_mut()
        .downcast_mut::<drawings::RectanglePayload>()
        .expect("a rectangle carries a rectangle payload")
        .extend_left = true;
    assert!(active(&drawings), "extended left, it is active there");
}

/// A band run to the chart edges paints across the whole width, but a
/// double click that misses its border and fill still belongs to the chart
/// outside the drawn rectangle: the view snaps back to live, and the band
/// keeps its extent.
#[test]
fn an_extended_outline_band_leaves_the_charts_double_click_to_the_chart() {
    let (mut app, ctx, _commands) = drawn_rectangle_with_fill(0);
    let (left, _) = drawn_sides(&app);
    click(&mut app, &ctx, egui::pos2(left + BAND_INSET, MID_Y));
    wait_out_the_click_sequence(&mut app, &ctx);
    let (_, right) = drawn_sides(&app);
    click(&mut app, &ctx, egui::pos2(right - BAND_INSET, MID_Y));
    assert_eq!(extent(&app), (true, true));
    wait_out_the_click_sequence(&mut app, &ctx);
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        let slots = pane.slots();
        pane.model.viewport.pan_pixels(120.0, slots);
    }
    run_frame(&mut app, &ctx);
    assert!(!app.active_tab().flow_pane.model.viewport.follows_live());
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_area.expect("the chart was painted");
    let ys: Vec<_> = pane.drawings.items()[0]
        .points
        .iter()
        .map(|point| price_y(&app, PaneSide::Flow, point.price))
        .collect();
    let top = ys[0].min(ys[1]);
    let bottom = ys[0].max(ys[1]);
    let (left, _) = drawn_sides(&app);
    let position = egui::pos2((chart.left() + left) / 2.0, (top + bottom) / 2.0);
    assert!(
        position.x < left - BAND_INSET,
        "outside the original rectangle"
    );
    assert!(position.y > top + BAND_INSET && position.y < bottom - BAND_INSET);
    assert!(
        chart.contains(position),
        "the double click must reach the chart"
    );
    assert!(
        pane.frame
            .capsules
            .iter()
            .flatten()
            .all(|rect| !rect.contains(position))
    );
    assert!(
        app.surfaces
            .drawing_chrome
            .context_bar_rect()
            .is_none_or(|rect| !rect.contains(position))
    );
    double_click(&mut app, &ctx, position);
    assert!(
        app.active_tab().flow_pane.model.viewport.follows_live(),
        "the chart's double click snapped to live at {position:?}"
    );
    assert_eq!(extent(&app), (true, true), "the band held at {position:?}");
}

/// A held modifier yields to a drawing's point handles only: a corner keeps
/// its press, while a side line, like the body, leaves it to the order aim.
#[test]
fn a_modifier_press_on_a_side_line_still_rests_the_order() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    let (left, _) = drawn_sides(&app);
    click_chart_with(
        &mut app,
        &ctx,
        egui::pos2(left, TOP),
        egui::Modifiers::SHIFT,
    );
    run_frame(&mut app, &ctx);
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "a corner keeps the press"
    );
    assert!(
        !app.surfaces.alerts.is_open(),
        "the drawing alert action must stay clear of the corner handle"
    );
    // The corner's press selected it, which may narrow the canvas.
    let (left, _) = drawn_sides(&app);
    click_chart_with(
        &mut app,
        &ctx,
        egui::pos2(left, MID_Y),
        egui::Modifiers::SHIFT,
    );
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "the side line leaves the press to the aim"
    );
}

/// A locked, filled zone is not a grip: a drag inside it pans the chart and
/// leaves the zone where it is. The trader's frozen chart was this zone,
/// extended across the pane, taking every press.
#[test]
fn a_drag_inside_a_locked_filled_rectangle_pans_the_chart() {
    let (mut app, ctx, _commands) = drawn_rectangle();
    app.active_tab_mut()
        .flow_pane
        .drawings
        .set_selected_locked(true);
    let edge = |app: &QuantickApp| {
        let pane = &app.active_tab().flow_pane;
        pane.model.viewport.right_edge_bar(pane.slots())
    };
    let before = edge(&app);
    let points = app.active_tab().flow_pane.drawings.items()[0]
        .points
        .clone();
    let inside = egui::pos2((LEFT + RIGHT) / 2.0, MID_Y);
    drag_chart(&mut app, &ctx, inside, inside + egui::vec2(80.0, 0.0));
    assert_ne!(edge(&app), before, "the drag pans the chart");
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].points,
        points,
        "the locked zone stays put"
    );
}
