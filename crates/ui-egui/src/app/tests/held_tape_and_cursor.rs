use super::*;

/// Trader 2026-10-07, WIN with the map on the tape and off the candles:
/// dragging the tape into the past took every heatmap band off it and left
/// the bubbles alone. The history still held the book for that stretch.
#[test]
fn a_tape_panned_into_the_past_keeps_its_book() {
    use quantick_layers::OrderflowSwitch;

    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);

    let painted = |app: &mut QuantickApp, tape_depth: bool| {
        app.active_tab_mut()
            .tape_mut()
            .switch_layer(OrderflowSwitch::TapeDepth, tape_depth);
        let (output, lane) = held_at(app, &ctx, 35_000);
        lane_mesh_vertices(&output, lane)
    };
    let without = painted(&mut app, false);
    let with = painted(&mut app, true);
    assert!(
        with > without,
        "the past tape draws the book it stood beside: {with} vertices with the map, {without} without"
    );
}

/// A held tape whose window opens before the first captured book marks it from
/// the lane's opening, where the clamp puts the gap's edge, and writes nothing
/// over it: the reason is the hover's and the read's.
#[test]
fn a_held_tape_before_the_captured_book_marks_it_without_words() {
    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);
    let (output, lane) = held_at(&mut app, &ctx, 22_500);
    let texts = lane_texts(&output, lane);
    assert!(
        !texts.iter().any(|text| text == "No book recorded yet"),
        "the stretch before capture carries no words: {texts:?}"
    );
}

/// The cursor over a held tape reads the bands painted there: the wall of 50
/// the past stood beside, never today's 7 underneath. Asked the way the
/// control plane's pointer asks, with the geometry the frame painted.
#[test]
fn the_cursor_reads_the_book_a_held_tape_paints() {
    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);
    let (_, lane) = held_at(&mut app, &ctx, 35_000);
    let quantities: Vec<_> = lane_cells(&app, lane)
        .into_iter()
        .map(|cell| (cell.side, cell.quantity))
        .collect();
    assert!(
        quantities.contains(&(quantick_orderbook::BookSide::Bid, Decimal::from(50))),
        "the held wall is under the cursor: {quantities:?}"
    );
    assert!(
        !quantities
            .iter()
            .any(|(_, quantity)| *quantity == Decimal::from(7)),
        "today's book is not: {quantities:?}"
    );
}

/// The live strip beside the tape narrows the candles, never the tape: the cursor,
/// reading the pane as `control_pointer_hit` does, finds on a live tape with the
/// strip shown the very cells the tape painted right of the divider.
#[test]
fn the_cursor_reads_the_live_tape_unmoved_by_the_strip() {
    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);
    let flow = &mut app.active_tab_mut().flow_pane;
    flow.set_layer_visible(ChartLayer::LiveStrip, true, &mut Default::default());
    for _ in 0..3 {
        app.active_tab_mut().tape_mut().flush_for_test();
        run_frame(&mut app, &ctx);
    }
    assert!(app.active_tab().tape().tape_end().is_live(), "a live tape");
    let strip = quantick_chart::side_columns::candle::LIVE_STRIP_WIDTH_PX;
    let pane = &app.active_tab().flow_pane;
    let divider = pane.frame.lane_divider_x.expect("the divider");
    assert_eq!(
        pane.frame.candles_right,
        Some(divider - strip),
        "on the trail"
    );
    assert_eq!(
        app.active_tab().tape().trail_strip_px,
        strip,
        "from a live edge"
    );
    let lane = lane_rect(&app);
    let columns: Vec<_> = (lane.left() as i32..lane.right() as i32)
        .step_by(6)
        .collect();
    let at = |x: &i32| egui::Rect::from_x_y_ranges(*x as f32..=*x as f32, lane.y_range());
    let read: Vec<_> = columns.iter().map(|x| lane_cells(&app, at(x))).collect();
    // The painted tape alone, measured from the divider with no strip to subtract.
    app.active_tab_mut().tape_mut().trail_strip_px = 0.0;
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("laid out").egui();
    let painted: Vec<Vec<_>> = columns
        .iter()
        .map(|x| {
            let rect = at(x);
            (rect.top() as i32..rect.bottom() as i32)
                .step_by(2)
                .filter_map(|y| {
                    let at = egui::pos2(rect.center().x, y as f32);
                    let tape = app.active_tab().tape();
                    tape.control_flow_cell_at(
                        crate::scene_painter::pixel_rect(chart),
                        &pane.model.viewport,
                        pane.slots(),
                        divider,
                        false,
                        crate::drawings::px(at),
                    )
                })
                .collect()
        })
        .collect();
    assert!(
        painted.iter().any(|column| !column.is_empty()),
        "the book is under the cursor"
    );
    assert_eq!(read, painted);
}

/// A band on a held tape is the past, never the live lane: the cursor's
/// snapshot says it is not live and names the instant the tape is held at,
/// so a reader cannot take the held book for today's.
#[test]
fn the_cursor_over_a_held_band_reports_the_held_instant_not_live() {
    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);
    let (_, lane) = held_at(&mut app, &ctx, 35_000);
    let held = app.active_tab().tape().tape_end().past_ms();
    assert!(held.is_some(), "held in the past");
    let cells: Vec<_> = lane_cells(&app, lane)
        .into_iter()
        .map(crate::control::flow_cell_snapshot)
        .collect();
    assert!(!cells.is_empty(), "the held book is under the cursor");
    for cell in &cells {
        assert!(!cell.live_lane, "a held band is not live: {cell:?}");
        assert_eq!(
            cell.held_tape_end_unix_ms, held,
            "the snapshot names the held instant: {cell:?}"
        );
    }
}

/// Wiring: a click on "+ columns" opens the list, a tick there stands the next
/// column, and a pointed column's close mark takes it away; each is the call the
/// layer menu sends. A column of the list alone adds no row to that menu.
#[test]
fn the_column_list_and_the_close_mark_switch_the_columns() {
    let ctx = egui::Context::default();
    let mut app = recorded_book(&ctx);
    let click = |app: &mut QuantickApp, at: egui::Pos2| {
        for pressed in [true, false] {
            run_frame_with_events(app, &ctx, press_at(at, pressed));
        }
    };
    let settle = |app: &mut QuantickApp| {
        for _ in 0..3 {
            app.active_tab_mut().tape_mut().flush_for_test();
            run_frame(app, &ctx);
        }
        run_frame(app, &ctx)
    };
    let flow = &mut app.active_tab_mut().flow_pane;
    flow.set_layer_visible(ChartLayer::Heatmap, true, &mut Default::default());
    flow.set_layer_visible(ChartLayer::LiveStrip, true, &mut Default::default());
    settle(&mut app);
    let names = |app: &QuantickApp| -> Vec<_> {
        let places = &app.active_tab().flow_pane.frame.column_places;
        places.iter().map(|place| place.column.name).collect()
    };
    assert_eq!(names(&app), ["candle"]);

    let row = app.active_tab().flow_pane.frame.column_row.clone();
    click(&mut app, row.expect("a door").door.egui().center());
    let open = settle(&mut app);
    let texts = painted_texts_at(&open);
    let (_, tick) = (texts.iter())
        .find(|(text, _)| text == "book now")
        .unwrap_or_else(|| panic!("the list names every column: {texts:?}"));
    click(&mut app, *tick);
    let ticked = painted_texts_at(&settle(&mut app));
    assert_eq!(names(&app), ["book now", "candle"]);
    let still = |(text, at): &(String, egui::Pos2)| text == "book now" && at == tick;
    assert!(ticked.iter().any(still), "the list stays under the pointer");
    let row = app.active_tab().flow_pane.frame.column_row.clone();
    click(&mut app, row.expect("a door").door.egui().center());
    let shut = painted_texts_at(&settle(&mut app));
    assert!(!shut.iter().any(still), "a second click shuts it: {shut:?}");

    let place = app.active_tab().flow_pane.frame.column_places[1];
    let mark = quantick_chart::side_columns::close_mark(place.rect)
        .expect("a mark")
        .egui();
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(mark.center())],
    );
    click(&mut app, mark.center());
    settle(&mut app);
    assert_eq!(names(&app), ["book now"]);
    let pane = &app.active_tab().flow_pane;
    assert!(!pane.layers.requested(ChartLayer::LiveStrip), "one switch");
}

/// With the live strip on the trail, a drag that previews the tape closed and then
/// comes back keeps one chart under the hand: the strip stays off the gutter while
/// the close is only shown, so the chart neither narrows nor resets the drag, and
/// the tape reopens under the hand.
#[test]
fn a_previewed_close_with_the_strip_shown_keeps_the_chart_and_reopens_under_the_hand() {
    use quantick_orderflow::LaneView;
    let (mut h, _, _) = tape_split();
    let flow = &mut h.state_mut().active_tab_mut().flow_pane;
    flow.set_layer_visible(ChartLayer::LiveStrip, true, &mut Default::default());
    h.step();
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let open = pane.frame.lane_divider_x.expect("the divider");
    let strip = quantick_chart::side_columns::candle::LIVE_STRIP_WIDTH_PX;
    assert_eq!(
        pane.frame.candles_right,
        Some(open - strip),
        "the strip is shown"
    );
    let (y, back) = (chart.center().y, open - 20.0);
    let step = |h: &mut AppHarness, x: f32| {
        step_events(h, vec![egui::Event::PointerMoved(egui::pos2(x, y))]);
        (h.state().active_tab().flow_pane.frame.chart_rect)
            .expect("laid out")
            .egui()
    };
    let press = egui::pos2(open, y);
    step_events(&mut h, press_at(press, true));
    for x in [open + 40.0, chart.right() - 30.0, chart.right() - 10.0] {
        assert_eq!(step(&mut h, x), chart, "the chart under the hand at {x}");
    }
    let shown = (h.state().active_tab().tape().cached_config().live_lane).shown_view();
    assert_eq!(shown, LaneView::CandlesOnly, "the close is previewed");
    for x in [open + 40.0, back] {
        assert_eq!(step(&mut h, x), chart, "the chart under the hand at {x}");
    }
    let release = egui::pos2(back, y);
    step_events(&mut h, press_at(release, false));
    h.step();
    assert_eq!(view_of(h.state()), LaneView::Beside);
    let divider = (h.state().active_tab().flow_pane.frame.lane_divider_x).expect("reopened");
    assert!(
        (divider - back).abs() < 1.0,
        "under the hand: {divider} for {back}"
    );
}
