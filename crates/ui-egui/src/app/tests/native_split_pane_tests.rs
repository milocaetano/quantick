//! One flow pane: tick candles left of the divider, the WIN tape right of it,
//! one price axis the tape fits. Switched off, the original tick chart.
use super::*;
use quantick_chart::indicator_views::PaneSizing;
use quantick_layers::{LayerFacts, LayerState};

/// The WIN source declaration, as a feed switch applies it.
fn native_split(app: &mut QuantickApp) {
    assert!(
        app.active_tab_mut()
            .tape_mut()
            .apply_preset("mini index regions")
    );
    let config = app.active_tab().tape().cached_config();
    assert!(config.native_tape() && !config.tape_only());
}

fn facts(app: &QuantickApp) -> LayerFacts {
    let capabilities = app.active_tab().capabilities(&app.config);
    app.active_tab().flow_pane.layer_facts(Some(capabilities))
}

#[test]
fn the_native_tape_sits_beside_the_candles_behind_a_draggable_divider() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state();
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let divider = pane
        .frame
        .lane_divider_x
        .expect("a divider between the candles and the tape");
    let lane = app.active_tab().tape().lane_width_px(chart.width());
    assert!((chart.right() - divider - lane).abs() < 1.0);
    assert!(
        divider - chart.left() >= chart.width() * 0.5,
        "the candles keep their side of the pane"
    );
    let facts = facts(app);
    assert!(facts.native_tape && !facts.tape_only);
    for layer in [
        ChartLayer::Footprint,
        ChartLayer::Drawings,
        ChartLayer::Bubbles,
        ChartLayer::CandleAggression,
    ] {
        assert!(
            LayerState::blocked(layer, facts).is_none_or(|block| !block.code.contains("tape")),
            "{layer:?} still paints left of the divider"
        );
    }

    // The divider is laid out by the first frame's draw, after that frame's
    // gestures ran, so its handle is first registered by the second frame. A
    // press is hit-tested against the handles of the frame before it: the
    // harness's two frames leave the handle on screen, as a trader always has.
    let y = chart.center().y;
    drag_on(
        &mut h,
        egui::pos2(divider, y),
        egui::pos2(divider - 100.0, y),
    );
    h.step();
    let app = h.state();
    let wider = app.active_tab().tape().lane_width_px(chart.width());
    assert!(
        (wider - (lane + 100.0)).abs() < 2.0,
        "dragging the divider left gives the tape more room: {lane} -> {wider}"
    );
    assert!(app.active_tab().tape().cached_config().native_tape());
}

/// The flow pane of a `height` px window, its tape `alone` or beside the
/// candles, with `cvds` CVD panes and, beside any, an EMA. A pane to `trade`
/// on has a live print at 100.05, the paper venue's mark and its cent tick.
fn tape_pane(height: f32, alone: bool, cvds: usize, trade: bool) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    switch_layer(&mut app, ChartLayer::TapeOnly, alone);
    let tab = app.active_tab_mut();
    if trade {
        let mut live = super::trade(201);
        live.price = Decimal::new(10005, 2);
        tab.ingest_live_trade_at(&live, live.timestamp_ms);
    }
    let ema = (cvds > 0).then_some("native.ema");
    for id in std::iter::repeat_n("native.cvd", cvds).chain(ema) {
        let source = quantick_chart::indicator_session::IndicatorSource::Native {
            id: id.to_owned(),
            values: Vec::new(),
        };
        tab.flow_pane.add_indicator(source);
    }
    let mut h = app_harness(app, egui::vec2(TEST_WINDOW.x, height));
    for _ in 0..3 {
        let tab = h.state_mut().active_tab_mut();
        tab.flow_pane.indicator_worker.flush();
        tab.tape_mut().flush_for_test();
        // A whole number of pixels, so both windows lay the tape out alike.
        for pane in tab.flow_pane.indicators.visible_panes_mut() {
            pane.sizing = PaneSizing::Manual(128.0);
        }
        h.step();
    }
    let panes = h.state().active_tab().flow_pane.indicators.visible_panes();
    assert_eq!(panes.count(), cvds);
    h
}

fn chart_of(h: &AppHarness) -> egui::Rect {
    let chart = h.state().active_tab().flow_pane.frame.chart_rect;
    chart.expect("laid out").egui()
}

/// A click over the tape rests an order at the price of its height, whatever
/// stands under the candles; the lowest one is 6 px off the tape's bottom edge.
#[test]
fn an_order_click_over_the_tape_rests_at_the_price_of_its_height() {
    for (alone, cvds) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let mut h = tape_pane(TEST_WINDOW.y, alone, cvds, true);
        let chart = chart_of(&h);
        // The shorter tape, over a CVD pane, has a cent more under a pixel.
        let lowest = 9992 + i64::from(!alone && cvds == 1);
        let prices = [10175, 10137, 10086, 10034, lowest];
        for (down, cents) in [0.12, 0.3, 0.55, 0.8, 1.0].into_iter().zip(prices) {
            let y = chart.top() + (chart.height() - 6.0) * down;
            let at = egui::pos2(chart.right() - 80.0, y);
            click_with(&mut h, at, egui::Modifiers::SHIFT);
            let orders = h.state().active_tab().paper.working_orders();
            let price = orders.last().and_then(|order| order.price);
            assert_eq!(price, Some(Decimal::new(cents, 2)), "{alone} {cvds} {down}");
        }
    }
}

/// Every shape seen inside `area`, with the part its clip shows.
fn shapes_in(h: &AppHarness, area: egui::Rect) -> Vec<(egui::Rect, String)> {
    let shapes = h.output().shapes.iter().map(|clipped| {
        let seen = (clipped.shape.visual_bounding_rect()).intersect(clipped.clip_rect);
        let drawn = match &clipped.shape {
            egui::Shape::Text(text) => format!("{:?}", text.galley.job),
            shape => format!("{shape:?}"),
        };
        (seen, drawn)
    });
    let inside = |(seen, _): &(egui::Rect, String)| seen.intersect(area).is_positive();
    shapes.filter(inside).collect()
}

/// Indicators belong to the candles: at equal size the tape paints the same
/// shapes with and without them, and one line closes it over an empty strip.
#[test]
fn the_tape_paints_the_same_with_and_without_indicators() {
    let tape_side = |height, cvds| {
        let mut h = tape_pane(height, false, cvds, false);
        // The view holds the fit of the height it opened at: fit this one afresh.
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.price_view.reset();
        pane.frame.auto_range = None;
        h.step();
        let (frame, chart) = (&h.state().active_tab().flow_pane.frame, chart_of(&h));
        let left = frame.lane_divider_x.unwrap() + 2.0;
        let side = egui::Rect::from_x_y_ranges(left..=chart.right() - 2.0, chart.top()..=height);
        let mut shapes = shapes_in(&h, side);
        // The canvas behind the pane, down to the time strip's bottom.
        shapes.retain(|(seen, _)| *seen != frame.plot_area.unwrap().egui());
        (chart, shapes)
    };
    let (chart, with) = tape_side(TEST_WINDOW.y, 2);
    let strip = tape_side(TEST_WINDOW.y, 0).0.bottom() - chart.bottom();
    assert!(strip > 10.0, "the CVD panes take room under the tape");
    let (same, without) = tape_side(TEST_WINDOW.y - strip, 0);
    assert_eq!(same, chart);
    let starting = |shapes: &[(egui::Rect, String)], from: f32, to: f32| -> Vec<_> {
        let inside = shapes
            .iter()
            .filter(|(seen, _)| from <= seen.top() && seen.top() < to);
        inside.cloned().collect()
    };
    let (top, edge) = (chart.top() - 1.0, chart.bottom() - 1.0);
    let tape = starting(&with, top, edge);
    assert!(!tape.is_empty(), "the tape painted");
    assert_eq!(tape, starting(&without, top, edge));
    for (seen, shape) in &tape {
        assert!(seen.bottom() < edge + 1.1, "past the bottom edge: {shape}");
    }
    let under = starting(&with, edge, edge + strip - 1.0);
    assert_eq!(under.len(), 1, "one line closes the tape: {under:?}");
    assert_eq!(under[0].0.center().y, chart.bottom());
    assert!(under[0].0.height() < 2.0);
}

/// The tape alone gives a CVD pane no room: the same picture as without it,
/// down to the price a buy aims at 6 px off the bottom edge.
#[test]
fn the_tape_alone_takes_the_whole_height() {
    let [with, without] = [1, 0].map(|cvds| {
        let mut h = tape_pane(TEST_WINDOW.y, true, cvds, true);
        let chart = chart_of(&h);
        let at = chart.right_bottom() - egui::vec2(80.0, 6.0);
        move_with(&mut h, at, egui::Modifiers::SHIFT);
        // Right of the names an indicator keeps in the pane's corner, to the gutter.
        let plot = h.state().active_tab().flow_pane.frame.plot_area;
        shapes_in(&h, plot.unwrap().egui().with_min_x(chart.center().x))
    });
    assert!(with.iter().any(|(_, shape)| shape.contains("99.92")));
    assert_eq!(with, without);
}

/// A sub-pane's resize edge, name row and collapsed strip end with the
/// candles: under the tape the pointer finds none of them.
#[test]
fn a_sub_pane_takes_the_pointer_under_the_candles_only() {
    use egui::CursorIcon::{Default, PointingHand, ResizeVertical};
    let mut h = tape_pane(TEST_WINDOW.y, false, 1, true);
    let (open, shut) = (PaneSizing::Manual(128.0), PaneSizing::Collapsed);
    let targets = [(open, 0.0, ResizeVertical), (open, 9.0, PointingHand)];
    for (sizing, down, icon) in targets.into_iter().chain([(shut, 10.0, PointingHand)]) {
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.indicators.visible_panes_mut().next().unwrap().sizing = sizing;
        h.step();
        let chart = chart_of(&h);
        let icons = [chart.left() + 100.0, chart.right() - 80.0].map(|x| {
            let at = egui::pos2(x, chart.bottom() + down);
            let moved = move_with(&mut h, at, egui::Modifiers::NONE);
            moved.platform_output.cursor_icon
        });
        assert_eq!(icons, [icon, Default], "{sizing:?}, {down} px down");
    }
    // So the tape's lowest pixels take an order, not a resize.
    let at = chart_of(&h).right_bottom() - egui::vec2(80.0, 2.0);
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    assert_eq!(h.state().active_tab().paper.working_orders().len(), 1);
}

/// A drag over the candles pans them through history and, up and down, the
/// shared price axis (trader 2026-09-29: up and down back, as before); it
/// never moves the tape's time. The tape off, the original chart.
#[test]
fn dragging_the_candles_pans_them_and_the_shared_axis_but_never_the_tapes_time() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state();
    let (chart, divider, total) = {
        let pane = &app.active_tab().flow_pane;
        let total =
            pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
        (
            pane.frame.chart_rect.unwrap().egui(),
            pane.frame.lane_divider_x.unwrap(),
            total,
        )
    };
    let window = app.active_tab().tape().live_lane_window();
    let start = egui::pos2((chart.left() + divider) / 2.0, chart.center().y);
    let end = start + egui::vec2(180.0, 90.0);
    let edge = app
        .active_tab()
        .flow_pane
        .model
        .viewport
        .right_edge_bar(total);
    drag_on(&mut h, start, end);
    h.step();
    let app = h.state();
    let pane = &app.active_tab().flow_pane;
    assert!(
        pane.model.viewport.right_edge_bar(total) < edge,
        "the candles moved back through history"
    );
    assert!(
        !pane.price_view.is_auto(),
        "the shared axis panned: manual Y"
    );
    let tape = app.active_tab().tape();
    assert!(tape.tape_end().is_live(), "the tape's time did not move");
    assert_eq!(tape.live_lane_window(), window);

    // Tape off: the original tick chart, candle fit and original gestures.
    switch_layer(h.state_mut(), ChartLayer::TapeChart, false);
    h.step();
    let app = h.state();
    let off = &app.active_tab().flow_pane.frame;
    let rail = off.candles_right.map(|x| chart.right() - x);
    assert_eq!(off.lane_divider_x, None, "no lane");
    assert_eq!(rail, None);
    assert!(!facts(app).native_tape);
    drag_on(&mut h, start, end);
    h.step();
    assert!(
        !h.state().active_tab().flow_pane.price_view.is_auto(),
        "without the tape a vertical drag pans prices, as it always did"
    );
}

/// With the tape off the time labels and the candles share the right edge left of
/// the rail, so every label stands exactly under its bar.
#[test]
fn candles_only_time_labels_stand_under_their_bars() {
    let (mut app, _commands) = app_with_history(50);
    switch_layer(&mut app, ChartLayer::TapeChart, false);
    let mut h = pinned_harness(app, TEST_WINDOW);
    let px_per_bar = 11.0;
    let flow = &mut h.state_mut().active_tab_mut().flow_pane;
    flow.model.viewport.set_px_per_bar(px_per_bar);
    h.step();
    let output = h.output();
    let pane = &h.state().active_tab().flow_pane;
    let frame = &pane.frame;
    let strip = frame
        .time_strip
        .expect("the draw published the strip")
        .egui();
    let candles_right = frame.candles_right.unwrap_or(strip.right());
    let (viewport, total) = (pane.shown_viewport(), pane.slots());
    let bars: Vec<f32> = (0..total)
        .map(|index| viewport.x_center(index, candles_right, total))
        .collect();
    let labels: Vec<f32> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if strip.contains(text.visual_bounding_rect().center()) => {
                Some(text.visual_bounding_rect().center().x)
            }
            _ => None,
        })
        .collect();
    assert!(!labels.is_empty(), "the strip writes its clock");
    // The bars' own stretch: the strip's captions stand off to the left of it.
    let first_bar = bars[0] - px_per_bar;
    let labels: Vec<f32> = labels.into_iter().filter(|x| *x >= first_bar).collect();
    assert!(!labels.is_empty(), "a label stands under the bars");
    for x in labels {
        let nearest = bars
            .iter()
            .map(|bar| (bar - x).abs())
            .fold(f32::MAX, f32::min);
        assert!(nearest <= 1.0, "label at {x} is {nearest} px off its bar");
    }
}

/// Each mode starts at its own fit. A manual Y set beside the candles
/// belongs to the split; entering tape only from it starts the full tape at
/// its own fit, as entering it from the ordinary lane always did.
#[test]
fn entering_tape_only_from_the_split_starts_at_the_tapes_own_fit() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let auto = (h.state().active_tab())
        .flow_pane
        .frame
        .auto_range
        .expect("the split fits its axis");
    h.state_mut()
        .active_tab_mut()
        .flow_pane
        .price_view
        .pan(25.0, auto);
    h.step();
    assert!(
        !h.state().active_tab().flow_pane.price_view.is_auto(),
        "the split keeps the trader's own Y"
    );
    switch_layer(h.state_mut(), ChartLayer::TapeOnly, true);
    h.step();
    assert!(
        h.state().active_tab().flow_pane.price_view.is_auto(),
        "tape only opens at the tape's own fit"
    );
}

/// Gutter travel per frame in [`flip_travel`]: a steady hand, not a flick.
const DRAG_STEP_PX: f32 = 5.0;

/// The gutter travel main needs to flip from auto-fit:
/// `AXIS_ZOOM_DRAG_PX · ln(FLIP_SPAN_FACTOR · FLIP_REARM_FRACTION)`, about
/// 546px, where the bars are flat enough to turn over.
fn main_flip_travel_px() -> f32 {
    use quantick_chart::price_view::{FLIP_REARM_FRACTION, FLIP_SPAN_FACTOR};
    (150.0 * (FLIP_SPAN_FACTOR * FLIP_REARM_FRACTION).ln()) as f32
}

/// One continuous downward drag on the price gutter from auto-fit, the
/// market going quiet a third of the way in — a burst at one price, two
/// minutes on, so the prints the tape held age out of its window. Returns
/// the travel at which the chart turned over, `None` if 2000px never did.
fn flip_travel(mut app: QuantickApp) -> Option<f32> {
    for agg_id in 201..=400 {
        app.active_tab_mut()
            .ingest_live_trade_at(&trade(agg_id), 10_000 + agg_id as i64);
    }
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut().active_tab_mut().tape_mut().flush_for_test();
    h.run_steps(2);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    assert!(pane.price_view.is_auto());
    // The flow pane opens with "Flip on drag" off; the flip is what this measures.
    pane.price_view.set_flip_on_drag(true);
    let gutter = pane.frame.price_gutter;
    let start = gutter
        .expect("the draw published the gutter")
        .egui()
        .center();
    let press = press_at(start, true);
    step_with(&mut h, [press]);
    let mut travel = 0.0;
    while travel < 2000.0 {
        travel += DRAG_STEP_PX;
        if travel == 180.0 {
            for agg_id in 401..=440 {
                let mut print = trade(agg_id);
                print.timestamp_ms += 120_000;
                print.price = Decimal::from(101);
                let tab = h.state_mut().active_tab_mut();
                tab.ingest_live_trade_at(&print, 130_000 + agg_id as i64);
            }
            h.state_mut().active_tab_mut().tape_mut().flush_for_test();
        }
        let at = start + egui::vec2(0.0, travel);
        step_with(&mut h, [vec![egui::Event::PointerMoved(at)]]);
        if h.state().active_tab().flow_pane.price_view.is_inverted() {
            return Some(travel);
        }
    }
    None
}

/// The flip is a strong squeeze beside the tape exactly as without it
/// (trader 2026-09-30: dragging the axis turned the chart over far too
/// soon). The tape fits the shared axis to a few recent prints; when they
/// narrow, that fit shrinks under the drag, and a threshold measured against
/// it arrived early: 450px here, almost at once on an index tape whose one
/// quiet price fits a single point. With the tape on and off, the drag from
/// auto-fit flips only after main's travel.
#[test]
fn an_expanding_gutter_drag_flips_only_after_mains_travel_with_the_tape_on_or_off() {
    let main = main_flip_travel_px();

    let (app, _commands) = app_with_history(200);
    let off = flip_travel(app).expect("the tape off, the drag flips");
    assert!(
        off >= main && off <= main + 3.0 * DRAG_STEP_PX,
        "the tape off flips at main's travel: {off}px, main {main}px"
    );

    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let on = flip_travel(app).expect("beside the tape, the drag still flips");
    assert!(
        on >= main,
        "beside the tape the flip waits for main's travel: {on}px, main {main}px"
    );
}
