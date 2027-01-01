//! Shift/Alt order entry over the tape. The flow pane's tape lane shares the
//! pane's price axis, so the aim and its press work there exactly as they do
//! over candles, in every tape mode. The pane header keeps its own press.
use super::super::drawing_magnet_tests::bar_x;
use super::*;
use quantick_engine::Side;
use quantick_paper::desk::geometry::{CLICK_TRAVEL_PX, CREATE_DECIDE_THRESHOLD_PX};

/// The tape modes a flow pane offers, and how a test enters each.
#[derive(Debug, Clone, Copy)]
enum TapeMode {
    /// The tape lane beside the candles, the shipped default.
    Chart,
    /// The tape alone across the whole plot.
    Only,
    /// The WIN source's native tape beside its tick candles.
    Native,
}

/// A flow pane with 200 backfilled prints in `mode`, then one live print at
/// 100.05: it marks the paper venue and teaches it a cent tick, so a level
/// a quarter down the plot is a real price above the mark. Laid out by the
/// harness's two setup frames, so the divider is published.
fn tape_app(mode: TapeMode) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    match mode {
        TapeMode::Chart => switch_layer(&mut app, ChartLayer::TapeChart, true),
        TapeMode::Only => switch_layer(&mut app, ChartLayer::TapeOnly, true),
        TapeMode::Native => assert!(
            app.active_tab_mut()
                .tape_mut()
                .apply_preset("mini index regions")
        ),
    }
    let live = quantick_engine::Trade {
        price: Decimal::new(10005, 2),
        ..trade(201)
    };
    app.active_tab_mut()
        .ingest_live_trade_at(&live, live.timestamp_ms);
    let h = app_harness(app, TEST_WINDOW);
    let mark = h.state().active_tab().paper.mark_price();
    assert_eq!(mark, Some(live.price), "{mode:?}: the live mark");
    h
}

/// The flow pane's plot, tape lane included.
fn plot(app: &QuantickApp) -> egui::Rect {
    pane_chart(app, PaneSide::Flow)
}

/// A quarter down the plot, at `x`: above the mark in every mode's fit.
fn at_x(app: &QuantickApp, x: f32) -> egui::Pos2 {
    let chart = plot(app);
    egui::pos2(x, chart.top() + chart.height() * 0.25)
}

/// The middle of the tape lane, a quarter down the plot.
fn on_the_tape(app: &QuantickApp) -> egui::Pos2 {
    at_x(app, (divider_x(app) + plot(app).right()) / 2.0)
}

/// The price a press at `at` should rest at: the pane's own axis, snapped
/// to the venue's tick.
fn pointer_price(app: &QuantickApp, at: egui::Pos2) -> Decimal {
    let raw = price_at_y(app, PaneSide::Flow, at.y);
    app.active_tab().paper.account().snap(raw)
}

/// The row an order at `price` paints on.
fn row_of(app: &QuantickApp, price: Decimal) -> f32 {
    let price = rust_decimal::prelude::ToPrimitive::to_f64(&price).expect("a price");
    price_y(app, PaneSide::Flow, price)
}

/// The working orders, as (side, price).
fn resting(app: &QuantickApp) -> Vec<(Side, Decimal)> {
    let orders = app.active_tab().paper.working_orders().iter();
    Vec::from_iter(orders.map(|order| (order.side, order.price.expect("a resting order"))))
}

fn the_order(app: &QuantickApp) -> (Side, Decimal) {
    let orders = resting(app);
    assert_eq!(orders.len(), 1, "one press, one order: {orders:?}");
    orders[0]
}

/// The buy key, the sell key, and each side armed from the ticket.
const HANDS: [(egui::Modifiers, Side); 4] = [
    (egui::Modifiers::SHIFT, Side::Buy),
    (egui::Modifiers::ALT, Side::Sell),
    (egui::Modifiers::NONE, Side::Buy),
    (egui::Modifiers::NONE, Side::Sell),
];

fn hand_app(mode: TapeMode, (keys, side): (egui::Modifiers, Side)) -> AppHarness {
    let mut h = tape_app(mode);
    if keys.is_none() {
        arm(h.state_mut(), side);
    }
    h
}

/// A drag pans and sends nothing; the click after it rests the only order.
#[test]
fn a_drag_pans_and_the_click_after_it_rests_the_only_order() {
    let mut wrong = vec![];
    for mode in [TapeMode::Chart, TapeMode::Only, TapeMode::Native] {
        for ((keys, side), travel) in HANDS.into_iter().flat_map(|k| [(k, 60.0), (k, -60.0)]) {
            let mut h = hand_app(mode, (keys, side));
            let start = at_x(h.state(), divider_x(h.state()) + 40.0);
            let [end, at] = [1.0, 1.5].map(|far| start + egui::vec2(0.0, travel * far));
            let before = pointer_price(h.state(), end);
            drag_with(&mut h, start, end, keys);
            let pans = pointer_price(h.state(), end) != before;
            let dragged = resting(h.state());
            move_with(&mut h, at, keys);
            let price = pointer_price(h.state(), at);
            click_with(&mut h, at, keys);
            let got = (pans, dragged, resting(h.state()));
            if got != (true, vec![], vec![(side, price)]) {
                wrong.push(format!("{mode:?} {keys:?} {travel}: {got:?}"));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

#[test]
fn a_click_is_read_where_the_button_moved() {
    let max = egui::InputOptions::default().max_click_dist;
    assert_eq!(CLICK_TRAVEL_PX, max);
    let mut wrong = vec![];
    for (keys, side) in HANDS {
        let split = || {
            let mut h = hand_app(TapeMode::Chart, (keys, side));
            (h.state_mut().active_tab_mut()).set_layout(CanvasLayout::TimeAndFlow);
            step_with(&mut h, [vec![], vec![]]);
            h
        };
        let h = split();
        let at = on_the_tape(h.state());
        let near = at + egui::vec2(0.0, 1.0);
        let far = h.state().active_tab().time_panes[0].frame.chart_area;
        let far = far.expect("a second chart").egui().center();
        let moved = |to| vec![egui::Event::PointerMoved(to)];
        let [down, up] = [true, false].map(|down| press_at(at, down));
        let back = vec![down.clone(), [moved(far), up.clone()].concat()];
        let click = vec![moved(at), [down.clone(), up.clone(), moved(far)].concat()];
        let key_up = vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)];
        let late = vec![down.clone(), [up, key_up, moved(far)].concat()];
        let mut slow = vec![vec![]; 60];
        slow[0] = down;
        slow.extend([moved(near), vec![], press_at(near, false)]);
        for (what, frames, sent) in [
            ("gone and back in the release's frame", back, None),
            ("a click in one frame, its label seen", click, Some(at)),
            ("hand and key gone in the release's frame", late, Some(at)),
            ("held for a second, trembling", slow, Some(at)),
        ] {
            let mut h = split();
            let want = sent.map(|at| (side, pointer_price(h.state(), at)));
            step_with_modifiers(&mut h, frames, keys);
            let got = resting(h.state());
            if got != Vec::from_iter(want) {
                wrong.push(format!("{keys:?}: {what}: {got:?}"));
            }
        }
    }
    assert_eq!(wrong, [""; 0]);
}

/// From `rest`, press at `from` with the hand at `to` by the end of that frame, and
/// let go there: `at_once`, in that same frame, or on the next.
fn flick(
    h: &mut AppHarness,
    rest: egui::Pos2,
    [from, to]: [egui::Pos2; 2],
    at_once: bool,
    keys: egui::Modifiers,
) {
    let moved = |at| vec![egui::Event::PointerMoved(at)];
    let click = [
        [press_at(from, true), moved(to)].concat(),
        press_at(to, false),
    ];
    let click = click.chunks(1 + usize::from(at_once)).map(<[_]>::concat);
    step_with_modifiers(h, [moved(rest)].into_iter().chain(click), keys);
}

/// A press on chrome is the chrome's, though the hand is off it, over the
/// chart, by the end of the press's own frame. Beside it the same click sends.
#[test]
fn a_press_that_leaves_chrome_within_its_frame_sends_nothing() {
    for ((keys, side), at_once) in HANDS.into_iter().flat_map(|k| [(k, false), (k, true)]) {
        let mut h = tape_app(TapeMode::Native);
        let start = at_x(h.state(), plot(h.state()).left() + 200.0);
        place_drawing(&mut h, "horizontal-line", &[start]);
        h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
        h.run_steps(2);
        if keys.is_none() {
            arm(h.state_mut(), side);
        }
        let bar = h.state().surfaces.drawing_chrome.context_bar_rect();
        let bar = bar.expect("the selection raised it").center_bottom();
        let grip = egui::pos2(divider_x(h.state()) + 5.0, bar.y + 3.0);
        // The bar first: a click takes the selection, and the bar with it.
        for (edge, out) in [(bar, egui::Vec2::Y), (grip, egui::Vec2::X)] {
            let [on, off] = [-2.0, 3.0].map(|by| edge + out * by);
            flick(&mut h, off, [on, off], at_once, keys);
            assert_eq!(resting(h.state()), [], "{keys:?} {side:?} {at_once} {on}");
        }
        click_with(&mut h, bar + egui::vec2(0.0, 3.0), keys);
        assert_eq!(the_order(h.state()).0, side, "beside the bar");
    }
}

/// With a key held, a press on a drawing's handle is the drawing's, though the hand
/// drifts off it, by less than a click, within the press's own frame.
#[test]
fn a_press_that_drifts_off_a_drawings_handle_within_its_frame_sends_nothing() {
    let drifts = [(9.0, 14.0), (11.0, 13.0), (11.0, 16.0)].map(|k| [(k, false), (k, true)]);
    for ((from, to), at_once) in drifts.into_iter().flatten() {
        for (keys, side) in [HANDS[0], HANDS[1]] {
            let mut h = tape_app(TapeMode::Chart);
            let start = at_x(h.state(), plot(h.state()).left() + 200.0);
            let end = start + egui::vec2(120.0, -20.0);
            place_drawing(&mut h, "trend-line", &[start, end]);
            h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
            h.run_steps(2);
            let at = h.state().active_tab().flow_pane.drawings.items()[0].points[0];
            let y = price_y(h.state(), PaneSide::Flow, at.price);
            let handle = egui::pos2(bar_x(h.state(), at.bar), y);
            let [from, to, clear] = [from, to, 40.0].map(|by| handle - egui::vec2(by, 0.0));
            flick(&mut h, to, [from, to], at_once, keys);
            assert_eq!(resting(h.state()), [], "{side:?} {from} {to} {at_once}");
            click_with(&mut h, clear, keys);
            assert_eq!(the_order(h.state()).0, side, "clear of the handle");
        }
    }
}

/// A flick onto a ✕ within the press's own frame, from the plot or from the price axis,
/// pressed no ✕: the order and the position stay, whatever the hand holds. A still
/// press there cancels.
#[test]
fn a_flick_onto_a_close_within_the_press_frame_cancels_and_closes_nothing() {
    use quantick_paper::desk::geometry::{clamp_tag_center, close_button_rect};
    let mark = Decimal::new(10005, 2);
    let live = |h: &mut AppHarness, id| {
        let print = quantick_engine::Trade {
            price: mark,
            ..trade(id)
        };
        let tab = h.state_mut().active_tab_mut();
        tab.ingest_live_trade_at(&print, print.timestamp_ms);
    };
    let bare = (egui::Modifiers::NONE, None);
    let hands = HANDS.map(|(keys, side)| (keys, keys.is_none().then_some(side)));
    for ((keys, armed), at_once) in
        (hands.into_iter().chain([bare])).flat_map(|k| [(k, false), (k, true)])
    {
        let mut h = tape_app(TapeMode::Only);
        let at = on_the_tape(h.state());
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let placed = the_order(h.state());
        h.state_mut().apply_toolbar_action(ToolbarAction::PaperBuy);
        live(&mut h, 202);
        if let Some(side) = armed {
            arm(h.state_mut(), side);
        }
        h.run_steps(2);
        let close = |app: &QuantickApp, price| {
            let (chart, y) = (plot(app), row_of(app, price));
            let center = clamp_tag_center(y, chart.top(), chart.bottom());
            let cross = close_button_rect(chart.right(), center).center();
            egui::pos2(cross.x, cross.y)
        };
        let rows = [placed.1, mark].into_iter();
        for (price, on_axis) in rows.flat_map(|price| [(price, false), (price, true)]) {
            let onto = close(h.state(), price);
            let axis = egui::pos2(plot(h.state()).right() + 8.0, onto.y);
            let from = if on_axis {
                axis
            } else {
                onto - egui::vec2(60.0, 30.0)
            };
            flick(&mut h, from, [from, onto], at_once, keys);
            let row =
                format!("{keys:?} {armed:?}, at once {at_once}, {price} from the axis {on_axis}");
            assert_eq!(resting(h.state()), [placed], "{row}");
            assert!(!h.state().active_tab().paper.gesture_active(), "{row}");
        }
        live(&mut h, 203);
        assert!(
            !h.state().active_tab().paper.is_flat(),
            "{keys:?} {armed:?}: closed"
        );
        h.run_steps(2);
        let onto = close(h.state(), placed.1);
        click_with(&mut h, onto, keys);
        assert_eq!(
            resting(h.state()),
            [],
            "{keys:?} {armed:?}: a still press cancels"
        );
    }
}

/// Both are back for the release, the key held all along: still nothing.
#[test]
fn a_press_that_lost_the_focus_or_the_screen_sends_nothing() {
    use quantick_control_handlers::home_tab::{leave_home, show_home};
    let mut wrong = vec![];
    for ((keys, side), home) in HANDS.into_iter().flat_map(|k| [(k, false), (k, true)]) {
        let mut h = hand_app(TapeMode::Chart, (keys, side));
        let at = on_the_tape(h.state());
        step_with(&mut h, [held(keys, press_at(at, true))]);
        if home {
            show_home(h.state_mut().as_window());
        }
        h.input_mut().focused = home;
        step_with(&mut h, [held(keys, vec![]), held(keys, vec![])]);
        leave_home(h.state_mut().as_window());
        h.input_mut().focused = true;
        step_with(&mut h, [held(keys, press_at(at, false))]);
        let got = resting(h.state());
        if !got.is_empty() {
            wrong.push(format!("{keys:?} {side:?}, home: {home}: {got:?}"));
        }
    }
    assert_eq!(wrong, [""; 0]);
}

/// The header's side switch is chrome, not a price: with the buy key down or a
/// ticket armed, a press on it moves the view, raises no aim and rests nothing.
#[test]
fn the_view_button_keeps_its_press_with_shift_down_and_under_an_armed_ticket() {
    use quantick_chart::pane_header::HeaderControl;
    use quantick_orderflow::LaneView;
    let view_button = |app: &QuantickApp| {
        let controls = &app.active_tab().flow_pane.header_controls;
        let side = HeaderControl::Side(quantick_orderflow::LaneSide::Tape);
        let painted = controls.iter().find(|(control, _)| *control == side);
        painted.expect("the header painted it").1.center()
    };
    let view = |app: &QuantickApp| app.active_tab().tape().cached_config().live_lane.view();

    for keys in [egui::Modifiers::SHIFT, egui::Modifiers::NONE] {
        let mut h = hand_app(TapeMode::Chart, (keys, Side::Sell));
        let at = view_button(h.state());
        move_with(&mut h, at, keys);
        assert!(!h.state().active_tab().paper.aiming(), "{keys:?} aims");
        click_with(&mut h, at, keys);
        assert_eq!(resting(h.state()), []);
        assert_eq!(view(h.state()), LaneView::CandlesOnly);
    }
}

/// Over the tape an order line is grabbed and dragged as over candles: the
/// aim stands down near it there, and the press must not fall into a dead
/// band between the two.
#[test]
fn an_order_line_drags_over_the_tape() {
    for mode in [TapeMode::Chart, TapeMode::Only] {
        let mut h = tape_app(mode);
        let at = on_the_tape(h.state());
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let (_, placed) = the_order(h.state());
        let line = egui::pos2(at.x, row_of(h.state(), placed));
        let lower = line + egui::vec2(0.0, 30.0);
        drag_on(&mut h, line, lower);
        let (_, moved) = the_order(h.state());
        // Less the travel that told the pull from a click.
        let end = lower - egui::vec2(0.0, CREATE_DECIDE_THRESHOLD_PX);
        assert_eq!(moved, pointer_price(h.state(), end), "{mode:?}: repriced");
    }
}

/// Tape only leaves the candles no width: the order's tag anchors at the
/// plot's right edge, and its ✕ there cancels the order.
#[test]
fn tape_only_cancels_from_the_tag_inside_the_plot() {
    let mut h = tape_app(TapeMode::Only);
    let at = on_the_tape(h.state());
    click_with(&mut h, at, egui::Modifiers::SHIFT);
    let (_, placed) = the_order(h.state());
    let chart = plot(h.state());
    let y = row_of(h.state(), placed);
    let center = quantick_paper::desk::geometry::clamp_tag_center(y, chart.top(), chart.bottom());
    let cross = quantick_paper::desk::geometry::close_button_rect(chart.right(), center).center();
    let cross = egui::pos2(cross.x, cross.y);
    assert!(chart.contains(cross), "the ✕ sits on the plot");
    move_with(&mut h, cross, egui::Modifiers::NONE);
    click_with(&mut h, cross, egui::Modifiers::NONE);
    assert_eq!(resting(h.state()), [], "the ✕ where it is painted cancels");
}

/// The lane divider's x on the flow pane.
fn divider_x(app: &QuantickApp) -> f32 {
    let divider = app.active_tab().flow_pane.frame.lane_divider_x;
    divider.expect("a tape lane on the flow pane")
}

/// Arm the ticket with the kind that rests above the mark.
fn arm(app: &mut QuantickApp, side: Side) {
    use quantick_trading::EntryKind::{Limit, Stop};
    let kind = if side == Side::Buy { Stop } else { Limit };
    app.active_tab_mut().paper.arm_for_tests(side, kind);
}

/// The divider's lane-side half resizes the lane under an armed ticket and
/// over an order line alike: the drag rests nothing and grabs nothing.
#[test]
fn the_lane_divider_resizes_under_an_armed_ticket_and_over_a_line() {
    for armed in [false, true] {
        let mut h = tape_app(TapeMode::Chart);
        let at = on_the_tape(h.state());
        click_with(&mut h, at, egui::Modifiers::ALT);
        let (_, price) = the_order(h.state());
        if armed {
            arm(h.state_mut(), Side::Sell);
        }
        let before = divider_x(h.state());
        let grip = egui::pos2(before + 2.0, at.y);
        let to = grip + egui::vec2(40.0, 0.0);
        step_events(&mut h, press_at(grip, true));
        let grabbed = h.state().active_tab().paper.gesture_active();
        assert!(!grabbed, "armed {armed}: the divider's press took the line");
        let held = vec![egui::Event::PointerMoved(grip + egui::vec2(20.0, 0.0))];
        let moved = vec![egui::Event::PointerMoved(to)];
        step_with(&mut h, [held, moved, press_at(to, false), vec![]]);
        let stayed = the_order(h.state()).1;
        assert_eq!(stayed, price, "armed {armed}: one order, where it was");
        let resized = (divider_x(h.state()) - before).abs() > 1.0;
        assert!(resized, "armed {armed}: the drag resized the lane");
    }
}

/// A closed side's rail is chrome like the divider: Shift on it rests
/// nothing. Closed candles leave the aim the tape, and a closed tape leaves
/// it the candles, each resting at the pointer's price.
#[test]
fn a_fold_rail_is_chrome_and_the_open_side_still_aims() {
    use quantick_orderflow::LaneFold;
    for fold in [LaneFold::Candles, LaneFold::Tape] {
        let mut h = tape_app(TapeMode::Chart);
        (h.state_mut().active_tab_mut().tape_mut()).edit_lane(|lane| {
            lane.drag_close = Some(fold.view());
            lane.release_drag_close()
        });
        h.step();
        let chart = plot(h.state());
        let rail = match fold {
            LaneFold::Candles => chart.left() + 4.0,
            _ => chart.right() - 4.0,
        };
        let on_rail = at_x(h.state(), rail);
        click_with(&mut h, on_rail, egui::Modifiers::SHIFT);
        assert_eq!(resting(h.state()), [], "{fold:?}: the rail is chrome");
        let at = at_x(h.state(), chart.center().x);
        let price = pointer_price(h.state(), at);
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let order = (Side::Buy, price);
        assert_eq!(the_order(h.state()), order, "{fold:?}: the open side aims");
    }
}

/// An order's line cut at the seam covers what one line across the pane did:
/// every stretch holds the very dashes of that line it touches, and the
/// stretches cover the plot once.
#[test]
fn an_order_line_cut_at_the_seam_covers_the_one_line() {
    use quantick_chart::paper_scene::{ORDER_DASH_PX, ORDER_GAP_PX};
    let segment = |shape| match shape {
        egui::Shape::LineSegment { points, stroke } => Some((points, stroke)),
        _ => None,
    };
    for (tape, only, stretches) in [(true, false, 2), (false, false, 1), (true, true, 1)] {
        let mut h = tape_app(TapeMode::Chart);
        switch_layer(h.state_mut(), ChartLayer::TapeChart, tape);
        switch_layer(h.state_mut(), ChartLayer::TapeOnly, only);
        h.run_steps(2);
        let at = at_x(h.state(), plot(h.state()).center().x);
        click_with(&mut h, at, egui::Modifiers::SHIFT);
        let price = the_order(h.state()).1;
        let shapes = move_with(&mut h, at + egui::vec2(0.0, 80.0), egui::Modifiers::NONE).shapes;
        let (chart, y) = (plot(h.state()), row_of(h.state(), price));
        let gutter = (h.state().active_tab().flow_pane.frame.price_gutter).unwrap();
        let dashes = |clip| {
            shapes
                .iter()
                .filter(move |s| s.clip_rect == clip)
                .filter_map(move |s| {
                    segment(s.shape.clone()).filter(|(p, _)| p[0].y == y && p[1].y == y)
                })
        };
        let mut clips: Vec<_> = shapes.iter().map(|s| s.clip_rect).collect();
        clips.sort_by(|a, b| a.left().total_cmp(&b.left()));
        clips.retain(|clip| dashes(*clip).next().is_some());
        clips.dedup();
        // A last dash that ends on the axis's edge touches the gutter's stretch too.
        let in_plot = clips
            .iter()
            .filter(|clip| clip.left() < gutter.left)
            .count();
        assert_eq!(in_plot, stretches, "tape {tape}, only {only}: {clips:?}");
        assert!(clips.windows(2).all(|p| p[0].right() == p[1].left()));
        assert!(clips[0].left() <= chart.left() && clips[stretches - 1].right() >= gutter.left);
        let pane = &h.state().active_tab().flow_pane;
        let inner = pane
            .frame
            .sides
            .inner_gutter(crate::scene_painter::flow_rect(chart));
        for clip in clips {
            // The trail's stretch stops where its own gutter starts.
            let right = inner
                .filter(|gutter| clip.left() < gutter.left)
                .map_or(clip.right(), |gutter| gutter.left);
            let stroke = dashes(clip).next().unwrap().1;
            let span_end = inner
                .filter(|gutter| clip.left() < gutter.left)
                .map_or(gutter.left, |gutter| gutter.left);
            let span = [chart.left(), span_end].map(|x| egui::pos2(x, y));
            let one = egui::Shape::dashed_line(&span, stroke, ORDER_DASH_PX, ORDER_GAP_PX);
            let one: Vec<_> = one
                .into_iter()
                .filter_map(segment)
                .filter(|(d, _)| {
                    let half = stroke.width / 2.0;
                    d[0].x - half <= right && d[1].x + half >= clip.left()
                })
                .collect();
            assert_eq!(
                Vec::from_iter(dashes(clip)),
                one,
                "tape {tape}, only {only}"
            );
        }
    }
}
