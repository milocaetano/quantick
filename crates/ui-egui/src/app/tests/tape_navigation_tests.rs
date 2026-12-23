//! The tape beside the candles moves like the tick chart: the wheel over it
//! zooms its window, a drag pans its price axis and its time, a double click
//! brings it back to live — and none of it moves the candles. The same moves
//! are one named call away, and read back.
use super::*;
use quantick_control_wire::local_invoke::ActionOrigin;
use quantick_control_wire::orderflow_settings::open_section;
use quantick_orderflow::tape_view::TapeEnd;

#[path = "canvas_click_tests.rs"]
mod canvas_click;

mod held_tape_and_cursor;
mod live_price_follow;
mod tape_drags_wheel_and_double_clicks;
mod tape_view_calls_and_folds;

const CAPABILITY: &str = "chart.tape_view.set";
/// The first print the fixture's tape retains: `trade(201)`.
const RETAINED_FROM: i64 = 21_100;

fn native_split(app: &mut QuantickApp) {
    assert!(
        app.active_tab_mut()
            .tape_mut()
            .apply_preset("mini index regions", false)
    );
    let config = app.active_tab().tape().cached_config();
    assert!(config.native_tape() && !config.tape_only());
}

/// A native split with its divider laid out, and a point on each side of it.
fn tape_split() -> (AppHarness, egui::Pos2, egui::Pos2) {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    // The backfill sized the capture grid, and that reset took its prints:
    // the tape retains what arrives from here, 21_100 onwards.
    for agg_id in 201..=400 {
        app.active_tab_mut()
            .ingest_live_trade_at(&trade(agg_id), 10_000 + agg_id as i64);
    }
    let mut h = app_harness(app, TEST_WINDOW);
    // The worker publishes what it retains; wait for it, then read it.
    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane.frame.lane_divider_x.expect("the divider");
    let y = chart.center().y;
    let tape = egui::pos2((divider + chart.right()) / 2.0, y);
    let candles = egui::pos2((chart.left() + divider) / 2.0, y);
    (h, tape, candles)
}

/// What the candles show: their zoom and where their right edge is.
fn candles_view(app: &QuantickApp) -> (f32, f32) {
    let pane = &app.active_tab().flow_pane;
    let total = pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
    (
        pane.model.viewport.px_per_bar(),
        pane.model.viewport.right_edge_bar(total),
    )
}

fn wheel(h: &mut AppHarness, at: egui::Pos2) {
    let wheel = vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 80.0),
            modifiers: egui::Modifiers::NONE,
        },
    ];
    step_with(h, [wheel, vec![]]);
}

/// A press and release of the middle button at `from` and `to`, moving
/// between them in one frame.
fn middle_drag(h: &mut AppHarness, from: egui::Pos2, to: egui::Pos2) {
    let middle = |position: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    let frames = [
        vec![egui::Event::PointerMoved(from), middle(from, true)],
        vec![egui::Event::PointerMoved(to)],
        vec![egui::Event::PointerMoved(to), middle(to, false)],
        vec![],
    ];
    step_with(h, frames);
}

fn input(app: &QuantickApp, fields: Value) -> Value {
    let mut payload = json!({
        "tab_id": app.runtime.tabs.active_id().to_string(),
        "pane_id": app.active_tab().flow_pane.id.to_string(),
    });
    for (key, value) in fields.as_object().unwrap() {
        payload[key] = value.clone();
    }
    payload
}

fn read_tape(app: &mut QuantickApp, client: &mut LocalClient) -> Value {
    let pane_id = app.active_tab().flow_pane.id.to_string();
    let (response, _) = unkeyed_call(
        app,
        client,
        "snapshot.read",
        json!({"scopes":["chart.summary"]}),
    );
    success_result(&response)["scopes"]["chart.summary"]["value"]["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pane| pane["pane_id"] == pane_id)
        .unwrap()["viewport"]["tape"]
        .clone()
}

/// A hand dragging the chart up and down over the tape, pressed at `at`:
/// every frame moves it 15 px down, then back up past the press, and a few
/// pixels sideways either way. Returns the tape's end after each frame.
fn jittery_vertical_drag(h: &mut AppHarness, at: egui::Pos2) -> Vec<TapeEnd> {
    step_with(h, [press_at(at, true)]);
    let sideways = [3.0, -2.0, 4.0, -3.0, 2.0, 3.0, -1.0, 2.0, -2.0, 3.0];
    let vertical = [
        15.0, 15.0, 15.0, 15.0, -15.0, -15.0, -15.0, -15.0, -15.0, 15.0,
    ];
    let mut pointer = at;
    let mut ends = Vec::new();
    for (dx, dy) in sideways.into_iter().zip(vertical) {
        pointer += egui::vec2(dx, dy);
        step_events(h, vec![egui::Event::PointerMoved(pointer)]);
        ends.push(h.state().active_tab().tape().tape_end());
    }
    step_with(h, [press_at(pointer, false), vec![]]);
    ends.push(h.state().active_tab().tape().tape_end());
    ends
}

/// The pane holds a manual price range centred on its last price, with
/// every bar of the frame's auto-fit still on the axis.
fn assert_last_price_centred(pane: &crate::pane::ChartPane) {
    use rust_decimal::prelude::ToPrimitive as _;
    let newest = pane
        .series
        .state
        .partial()
        .or(pane.series.state.bars().last());
    let last = newest.unwrap().close.to_f64().unwrap();
    let (low, high) = pane.price_view.manual_range().expect("a held frame");
    assert!(
        (f64::midpoint(low, high) - last).abs() < 1e-9,
        "{last} mid-axis in {low}..{high}"
    );
    let auto = pane.frame.auto_range.unwrap();
    assert!(low <= auto.0 && high >= auto.1, "no bar clipped");
}

/// Mesh vertices painted inside `lane`: what the depth map leaves there.
fn lane_mesh_vertices(output: &egui::FullOutput, lane: egui::Rect) -> usize {
    fn walk(shape: &egui::Shape, lane: egui::Rect, count: &mut usize) {
        match shape {
            egui::Shape::Mesh(mesh) => {
                *count += mesh
                    .vertices
                    .iter()
                    .filter(|vertex| lane.contains(vertex.pos))
                    .count();
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, lane, count)),
            _ => {}
        }
    }
    let mut count = 0;
    for clipped in output
        .shapes
        .iter()
        .filter(|clipped| clipped.clip_rect.intersects(lane))
    {
        walk(&clipped.shape, lane, &mut count);
    }
    count
}

/// The trader's WIN layout on a recorded book: the map off on the candles
/// and on on the tape, a bid wall of 50 at 100.5 and an ask wall at 101.0
/// from 21 s, the book's clock ticking every second between the prints, and
/// the bid cut to 7 at 39 s.
fn recorded_book(ctx: &egui::Context) -> QuantickApp {
    use quantick_layers::OrderflowSwitch;
    use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

    let (mut app, mut commands) = app_with_history(200);
    native_split(&mut app);
    let generation = take_capture_start(&mut commands);
    let flow = app.active_tab_mut().tape_mut();
    flow.switch_layer(OrderflowSwitch::Depth, false);
    flow.switch_layer(OrderflowSwitch::TapeDepth, true);
    flow.handle_depth_event(DepthEvent::Snapshot {
        symbol: "TESTUSDT".to_owned(),
        generation,
        observed_at_ms: 21_000,
        effective_at_ms: 21_000,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::new(1005, 1), Decimal::from(50)).unwrap()],
            vec![BookLevel::new(Decimal::new(1010, 1), Decimal::from(40)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    });
    let (mut update_id, mut book_ms) = (11, 22_000);
    for agg_id in 201..=400 {
        let print = trade(agg_id);
        while book_ms <= print.timestamp_ms {
            let bids = if book_ms == 39_000 {
                vec![BookLevel::new(Decimal::new(1005, 1), Decimal::from(7)).unwrap()]
            } else {
                Vec::new()
            };
            app.active_tab_mut()
                .tape_mut()
                .handle_depth_event(DepthEvent::Update {
                    symbol: "TESTUSDT".to_owned(),
                    generation,
                    event_time_ms: book_ms,
                    delta: BookDelta::new(update_id, update_id, bids, Vec::new()),
                });
            update_id += 1;
            book_ms += 1_000;
        }
        app.active_tab_mut()
            .ingest_live_trade_at(&print, 10_000 + agg_id as i64);
    }
    let flow = app.active_tab_mut().tape_mut();
    flow.set_live_lane_window(quantick_orderflow::LaneWindow::Fixed { ms: 3_000 });
    flow.flush_for_test();
    run_frame(&mut app, ctx);
    app
}

/// Hold the tape at `end_ms` until the engine has published it, and return
/// the next frame with the tape's pane.
fn held_at(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    end_ms: i64,
) -> (egui::FullOutput, egui::Rect) {
    app.active_tab_mut()
        .tape_mut()
        .set_tape_end(TapeEnd::Past { end_ms });
    for _ in 0..3 {
        app.active_tab_mut().tape_mut().flush_for_test();
        run_frame(app, ctx);
    }
    assert!(
        !app.active_tab().tape().tape_end().is_live(),
        "held in the past"
    );
    app.active_tab_mut().tape_mut().flush_for_test();
    let output = run_frame(app, ctx);
    (output, lane_rect(app))
}

fn lane_rect(app: &QuantickApp) -> egui::Rect {
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane.frame.lane_divider_x.expect("the divider");
    egui::Rect::from_min_max(egui::pos2(divider + 1.0, chart.top()), chart.max)
}

/// Text painted inside `lane`.
fn lane_texts(output: &egui::FullOutput, lane: egui::Rect) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if lane.contains(text.pos) => {
                Some(text.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

/// The cells under a cursor walked down the middle of `lane`, asked the way
/// the control plane's pointer asks, with the geometry the frame painted.
fn lane_cells(app: &QuantickApp, lane: egui::Rect) -> Vec<crate::orderflow_view::FlowCellHit> {
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    // The pointer's own reading: the candles' edge, as `control_pointer_hit` passes it.
    let history_right = pane.frame.candles_right.unwrap_or(chart.right());
    (lane.top() as i32..lane.bottom() as i32)
        .step_by(2)
        .filter_map(|y| {
            app.active_tab().tape().control_flow_cell_at(
                crate::scene_painter::pixel_rect(chart),
                &pane.model.viewport,
                pane.slots(),
                history_right,
                false,
                crate::drawings::px(egui::pos2(lane.center().x, y as f32)),
            )
        })
        .collect()
}

fn primary_drag(h: &mut AppHarness, from: egui::Pos2, to: egui::Pos2) {
    let middle = egui::pos2((from.x + to.x) / 2.0, from.y);
    let frames = [
        press_at(from, true),
        vec![egui::Event::PointerMoved(middle)],
        vec![egui::Event::PointerMoved(to)],
        press_at(to, false),
        vec![],
    ];
    step_with(h, frames);
}

fn lane_of(app: &QuantickApp) -> quantick_orderflow::LiveLaneStyle {
    app.active_tab().tape().cached_config().live_lane.clone()
}

/// The view the pane's two switches read, on the pane as the hand left it.
fn view_of(app: &QuantickApp) -> quantick_orderflow::LaneView {
    lane_of(app).view()
}

fn read_fold(app: &mut QuantickApp, client: &mut LocalClient) -> Value {
    let pane_id = app.active_tab().flow_pane.id.to_string();
    let scopes = json!({"scopes":["orderflow.bubbles"]});
    let (response, _) = unkeyed_call(app, client, "snapshot.read", scopes);
    success_result(&response)["scopes"]["orderflow.bubbles"]["value"]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|tab| tab["panes"].as_array().unwrap())
        .find(|pane| pane["pane_id"] == pane_id)
        .expect("the flow pane is readable")["bubbles"]["tape_fold"]
        .clone()
}

/// Text painted in the bottom time strip whose clip or anchor lies in
/// `x_from..x_to`: what a folded side would crowd its rail with. Its glyphs
/// must reach the pane's own strip: the drawing rail's icons, left of the
/// pane at the same height, are not the pane's labels.
fn strip_texts(app: &QuantickApp, output: &egui::FullOutput, x: (f32, f32)) -> Vec<String> {
    let frame = &app.active_tab().flow_pane.frame;
    let strip = frame.time_strip.expect("a strip").egui();
    let pane = frame.area.expect("the pane drew").egui();
    let band = egui::Rect::from_x_y_ranges(x.0..=x.1, strip.y_range());
    let pane_strip = egui::Rect::from_x_y_ranges(pane.x_range(), strip.y_range());
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text)
                if text.visual_bounding_rect().intersects(pane_strip)
                    && (band.contains(text.pos) || band.contains(clipped.clip_rect.center())) =>
            {
                Some(text.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

fn set_fold(app: &mut QuantickApp, fold: quantick_orderflow::LaneFold) {
    app.active_tab_mut().tape_mut().set_lane_fold(fold);
}

fn read_view(app: &mut QuantickApp, client: &mut LocalClient) -> Value {
    let pane_id = app.active_tab().flow_pane.id.to_string();
    let scopes = json!({"scopes":["orderflow.bubbles"]});
    let (response, _) = unkeyed_call(app, client, "snapshot.read", scopes);
    success_result(&response)["scopes"]["orderflow.bubbles"]["value"]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|tab| tab["panes"].as_array().unwrap())
        .find(|pane| pane["pane_id"] == pane_id)
        .expect("the flow pane is readable")["bubbles"]["tape_view"]
        .clone()
}

fn header_rect(
    app: &QuantickApp,
    control: quantick_chart::pane_header::HeaderControl,
) -> egui::Rect {
    app.active_tab()
        .flow_pane
        .frame
        .header_controls
        .iter()
        .find_map(|(painted, rect)| (*painted == control).then_some(*rect))
        .expect("the header painted it")
}

fn wheel_over_the_tape_with_the_bubble_settings_open(preset: &str) {
    let (mut h, _, _) = tape_split();
    // `tape_split` already wears the mini index look; any other one is put on.
    if preset != "mini index regions" {
        assert!((h.state_mut().active_tab_mut().tape_mut()).apply_preset(preset, false));
    }
    h.step();
    open_bubbles(h.state_mut());
    h.step();
    h.step();
    assert!(h.state().active_tab().tape().settings_panel.is_open());
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane.frame.lane_divider_x.expect("the divider");
    let tape = egui::pos2((divider + chart.right()) / 2.0, chart.center().y);
    let window = h.state().active_tab().tape().live_lane_window();
    let before = candles_view(h.state());
    // The pointer comes off the panel onto the tape, as the hand does, and
    // the panel is still open when the wheel lands.
    let panel = egui::pos2(chart.right() + 40.0, chart.center().y);
    step_events(&mut h, vec![egui::Event::PointerMoved(panel)]);
    assert!(h.state().active_tab().tape().settings_panel.is_open());
    wheel(&mut h, tape);
    assert_ne!(
        h.state().active_tab().tape().live_lane_window(),
        window,
        "the wheel over the tape zooms its window with the panel open"
    );
    assert!(h.state().active_tab().tape().settings_panel.is_open());
    assert_eq!(
        candles_view(h.state()),
        before,
        "and leaves the candles alone"
    );
}

/// Open the order-flow panel on Bubbles as the window menu's row does.
fn open_bubbles(app: &mut QuantickApp) {
    let tab = app.runtime.tabs.active_id();
    let open = open_section(tab, quantick_stores::ui_state::PanelSection::Bubbles);
    _ = app.control_action(open.id, open.version, ActionOrigin::Human, open.input);
}
