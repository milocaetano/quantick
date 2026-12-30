use super::*;

#[test]
fn the_tape_view_call_moves_the_tape_end_and_window_and_reads_them_back() {
    let (mut h, _, _) = tape_split();
    let before = candles_view(h.state());
    let directory = cockpit_gateway_on(&mut h, "tape-view-control");
    let mut client = cockpit_client(&directory);
    let live = read_tape(h.state_mut(), &mut client);
    assert_eq!(live["follows_live"], true);
    assert_eq!(live["retained_from_unix_ms"], RETAINED_FROM);

    let payload = input(
        h.state(),
        json!({
            "end": {"kind":"past","end_unix_ms":35_000},
            "window": {"kind":"fixed","ms":3_000},
        }),
    );
    let (response, _) = keyed_call(
        h.state_mut(),
        &mut client,
        "past",
        CAPABILITY,
        payload.clone(),
        "tape-past",
    );
    let (retry, _) = keyed_call(
        h.state_mut(),
        &mut client,
        "past-retry",
        CAPABILITY,
        payload,
        "tape-past",
    );
    assert_eq!(response.outcome, retry.outcome);
    let result = success_result(&response);
    assert_eq!(result["tape"]["follows_live"], false);
    assert_eq!(result["tape"]["end_unix_ms"], 35_000);
    assert_eq!(result["tape"]["window"]["fixed_ms"], 3_000);
    assert_eq!(result["tape"]["window_ms"], 3_000);
    h.step();
    assert_eq!(read_tape(h.state_mut(), &mut client), result["tape"]);
    assert_eq!(
        h.state().active_tab().tape().tape_end(),
        TapeEnd::Past { end_ms: 35_000 }
    );
    assert_eq!(
        candles_view(h.state()),
        before,
        "the call never moves the candles"
    );

    // Asked for an end before the retained tape, it reports where it held.
    let early = input(h.state(), json!({"end": {"kind":"past","end_unix_ms":0}}));
    let (held, _) = unkeyed_call(h.state_mut(), &mut client, CAPABILITY, early);
    assert_eq!(
        success_result(&held)["tape"]["end_unix_ms"],
        RETAINED_FROM + 1_500
    );

    let back = input(h.state(), json!({"end": {"kind":"live"}}));
    let (live, _) = unkeyed_call(h.state_mut(), &mut client, CAPABILITY, back);
    assert_eq!(success_result(&live)["tape"]["follows_live"], true);
    h.step();
    assert_eq!(read_tape(h.state_mut(), &mut client)["follows_live"], true);

    for fields in [
        json!({"end": {"kind":"past"}}),
        json!({"end": {"kind":"sometime"}}),
        json!({"window": {"kind":"fixed","ms":0}}),
        json!({"window": {"kind":"fixed","ms":-5}}),
        json!({}),
        json!({"end": {"kind":"live"}, "file": true}),
    ] {
        let payload = input(h.state(), fields);
        let (invalid, _) = unkeyed_call(h.state_mut(), &mut client, CAPABILITY, payload);
        assert_eq!(error_code(&invalid), Some(codes::INVALID_REQUEST));
    }
    let mut stale = input(h.state(), json!({"end": {"kind":"live"}}));
    stale["pane_id"] = json!(u64::MAX.to_string());
    let (unknown, _) = unkeyed_call(h.state_mut(), &mut client, CAPABILITY, stale);
    assert_eq!(error_code(&unknown), Some(codes::INVALID_REQUEST));
    gateway_off(&mut h, &directory);
}

/// Test agent D1 (review round 2, finding 8): the call is navigation, as
/// its descriptor says — the wheel's path. The window it sets moves the view
/// and is never filed as the asset's.
#[test]
fn the_tape_view_window_moves_the_view_and_is_not_filed() {
    let (mut h, _, _) = tape_split();
    h.state_mut().layers().maintain(false);
    let asset_window = |app: &QuantickApp| {
        let asset = app.active_tab().tape().asset().expect("bound");
        asset.filed().look.live_lane.window
    };
    let filed = asset_window(h.state());
    let window = quantick_orderflow::LaneWindow::Fixed { ms: 3_000 };
    assert_ne!(filed, window);
    let directory = cockpit_gateway_on(&mut h, "tape-view-navigation");
    let mut client = cockpit_client(&directory);
    let payload = input(h.state(), json!({"window": {"kind":"fixed","ms":3_000}}));
    let (response, _) = unkeyed_call(h.state_mut(), &mut client, CAPABILITY, payload);
    assert_eq!(
        success_result(&response)["tape"]["window"]["fixed_ms"],
        3_000
    );
    h.state_mut().layers().maintain(false);
    assert_eq!(h.state().active_tab().tape().live_lane_window(), window);
    assert_eq!(asset_window(h.state()), filed, "the asset keeps its window");
    gateway_off(&mut h, &directory);
}

/// The divider dropped near the right edge is the Tape switch off, and near the
/// left edge tape only: the one state, each with its rail, and a click on the rail
/// brings both sides back at the default width whatever width the lane had.
#[test]
fn dragging_the_divider_to_an_edge_is_that_view_and_its_rail_reopens_at_the_default() {
    use quantick_orderflow::LaneView;
    use quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE;
    let (mut h, _, _) = tape_split();
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane.frame.chart_rect.expect("the canvas laid out").egui();
    let open = pane.frame.lane_divider_x.expect("the divider");
    let y = chart.center().y;
    let pane_id = pane.id;
    let divider = |app: &QuantickApp| app.active_tab().flow_pane.frame.candles_right;
    let rail = format!("pane.{pane_id}.lane_rail");

    primary_drag(
        &mut h,
        egui::pos2(open, y),
        egui::pos2(chart.right() - 30.0, y),
    );
    assert_eq!(view_of(h.state()), LaneView::CandlesOnly);
    assert!(
        !lane_of(h.state()).enabled,
        "the very switch the segment reads"
    );
    assert_eq!(divider(h.state()), None, "the candles take the whole chart");
    let scene = observer_scene(h.state());
    assert_eq!(scene_control(&scene, &rail)["label"], "Tape rail");
    assert_eq!(
        scene_control(&scene, &rail)["availability"]["available"],
        true
    );
    assert_eq!(
        scene_control(&scene, &rail)["capability_id"],
        "orderflow.tape.fold.set"
    );

    click_at(&mut h, egui::pos2(chart.right() - 4.0, y));
    h.step();
    assert_eq!(view_of(h.state()), LaneView::Beside);
    assert_eq!(lane_of(h.state()).width_share, DEFAULT_LIVE_LANE_SHARE);
    let reopened = divider(h.state()).expect("the divider");
    let default_x = chart.right() - chart.width() * DEFAULT_LIVE_LANE_SHARE;
    assert!((reopened - default_x).abs() < 0.5, "{reopened}");
    let scene = observer_scene(h.state());
    let none = scene["controls"].as_array().unwrap().iter();
    assert!(
        none.clone().all(|control| control["control_id"] != rail),
        "no rail beside the candles"
    );

    primary_drag(
        &mut h,
        egui::pos2(reopened, y),
        egui::pos2(chart.left() + 30.0, y),
    );
    assert_eq!(view_of(h.state()), LaneView::TapeOnly);
    assert!(
        lane_of(h.state()).tape_only,
        "the very switch the segment reads"
    );
    let scene = observer_scene(h.state());
    assert_eq!(scene_control(&scene, &rail)["label"], "Trail rail");

    // A hand's jitter inside a click is still a click.
    let at = egui::pos2(chart.left() + 4.0, y);
    let to = at + egui::vec2(2.0, 1.0);
    let moved = |at| egui::Event::PointerMoved(at);
    step_events(&mut h, vec![moved(at)]);
    step_events(&mut h, vec![pointer_button(at, true)]);
    step_events(&mut h, vec![moved(to)]);
    step_events(&mut h, vec![pointer_button(to, false)]);
    h.step();
    assert_eq!(view_of(h.state()), LaneView::Beside);
    assert_eq!(lane_of(h.state()).width_share, DEFAULT_LIVE_LANE_SHARE);
}

/// A side closed by button reopens by dragging its rail: the rail takes the
/// drag and the tape opens under the hand.
#[test]
fn a_button_closed_side_reopens_by_dragging_its_rail() {
    use quantick_orderflow::LaneView;
    for (closed, from_right) in [(LaneView::CandlesOnly, true), (LaneView::TapeOnly, false)] {
        let (mut h, _, _) = tape_split();
        (h.state_mut().active_tab_mut().tape_mut()).set_lane_view(closed);
        h.step();
        h.step();
        let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
        let y = chart.center().y;
        let (grab, drop) = if from_right {
            (chart.right() - 4.0, chart.right() - 300.0)
        } else {
            (chart.left() + 4.0, chart.left() + 300.0)
        };
        primary_drag(&mut h, egui::pos2(grab, y), egui::pos2(drop, y));
        assert_eq!(view_of(h.state()), LaneView::Beside, "{closed:?}");
        let divider = (h.state().active_tab().flow_pane.frame.lane_divider_x).unwrap();
        assert!(
            (divider - drop).abs() < 0.5,
            "{closed:?}: {divider} at {drop}"
        );
    }
}

/// Beside a shut Trail or Tape the split still widens the flow chart, and no
/// strip past a handle on the split shows a resize cursor that does nothing.
/// Trail's handle stands on the split; Tape's has its price axis between.
#[test]
fn a_shut_side_leaves_the_split_to_the_charts() {
    use quantick_orderflow::LaneView;
    use quantick_workspace::canvas::{DockTarget, Edge, PaneKind};
    for (closed, outward) in [(LaneView::TapeOnly, -1.0), (LaneView::CandlesOnly, 1.0)] {
        let shut = || {
            let (mut h, _, _) = tape_split();
            let tab = h.state_mut().active_tab_mut();
            tab.set_layout(CanvasLayout::TimeAndFlow);
            tab.tape_mut().set_lane_view(closed);
            if closed == LaneView::CandlesOnly {
                let mut panes = tab.canvas.state.tree().panes().into_iter();
                let flow = panes.find(|(_, kind)| *kind == PaneKind::Flow);
                let flow = flow.expect("the flow pane").0;
                let left = DockTarget::Canvas(Edge::Left);
                assert!(tab.canvas.state.dock(flow, left).expect("docks"));
            }
            h.run_steps(3);
            h
        };
        let flow = |h: &AppHarness| {
            let frame = &h.state().active_tab().flow_pane.frame;
            let (chart, area) = (frame.chart_rect.unwrap(), frame.area.unwrap());
            (chart.egui(), area.egui())
        };
        let handle = |h: &AppHarness| {
            let pane = &h.state().active_tab().flow_pane;
            let painted = crate::pane::lane_rail::painted_rail(pane);
            painted.expect("the handle").1
        };
        // The split's line, by the pane's edge that faces the other chart.
        let line = |h: &AppHarness| {
            let (chart, area) = flow(h);
            if outward < 0.0 {
                chart.left() - 3.5
            } else {
                area.right() + 3.5
            }
        };
        // `inward` of the line, at the handle's height or above the handle.
        for (inward, above) in [(-3.0, 0.0), (0.0, 0.0), (5.0, 60.0)] {
            let mut h = shut();
            let width = flow(&h).0.width();
            let y = handle(&h).center().y - above;
            let from = egui::pos2(line(&h) - outward * inward, y);
            primary_drag(&mut h, from, from + egui::vec2(outward * 30.0, 0.0));
            let grown = flow(&h).0.width() - width;
            assert!((grown - 30.0).abs() < 1.5, "{closed:?} {inward}: {grown}");
            assert_eq!(view_of(h.state()), closed, "{inward}");
        }
        if closed == LaneView::CandlesOnly {
            continue;
        }
        let mut h = shut();
        let (left, y) = (flow(&h).0.left(), handle(&h).center().y);
        for at in [egui::pos2(left + 8.0, y - 60.0), egui::pos2(left + 14.0, y)] {
            step_events(&mut h, vec![egui::Event::PointerMoved(at)]);
            h.step();
            let cursor = h.output().platform_output.cursor_icon;
            assert_ne!(cursor, egui::CursorIcon::ResizeHorizontal, "{at:?}");
        }
        // Every painted column of the handle, the ones the split's grab covers too.
        let painted = handle(&h);
        for x in [
            painted.left() + 0.5,
            painted.center().x,
            painted.right() - 0.5,
        ] {
            let on = egui::pos2(x, y);
            let mut h = shut();
            step_events(&mut h, vec![egui::Event::PointerMoved(on)]);
            step_with(&mut h, [press_at(on, true), press_at(on, false)]);
            h.step();
            assert_eq!(view_of(h.state()), LaneView::Beside, "a click at {x}");
            let mut h = shut();
            primary_drag(&mut h, on, on + egui::vec2(200.0, 0.0));
            assert_eq!(view_of(h.state()), LaneView::Beside, "a drag right at {x}");
            let mut h = shut();
            let width = flow(&h).0.width();
            primary_drag(&mut h, on, on - egui::vec2(60.0, 0.0));
            let grown = flow(&h).0.width() - width;
            assert!(grown > 20.0, "a drag left at {x}: {grown}");
            assert_eq!(view_of(h.state()), closed, "at {x}");
        }
        // A drag that closes Trail stays the divider's, past the split too.
        let mut h = shut();
        let tab = h.state_mut().active_tab_mut();
        tab.tape_mut().set_lane_view(LaneView::Beside);
        h.run_steps(3);
        let width = flow(&h).0.width();
        let divider = h.state().active_tab().flow_pane.frame.lane_divider_x;
        let from = egui::pos2(divider.expect("the divider"), y);
        let moved = |x| vec![egui::Event::PointerMoved(egui::pos2(x, y))];
        step_with(&mut h, [press_at(from, true)]);
        step_with(
            &mut h,
            [moved(left + 30.0), moved(left - 40.0), moved(left - 80.0)],
        );
        assert!((flow(&h).0.width() - width).abs() < 0.5, "the split moved");
        let back = egui::pos2(from.x, y);
        step_with(&mut h, [moved(back.x), press_at(back, false), vec![]]);
        assert_eq!(view_of(h.state()), LaneView::Beside, "dragged back");
    }
}

/// The fold is the view by the side it closes, one named call away: permission-
/// checked, safe to retry, read back, allowed from every view.
#[test]
fn the_tape_fold_is_an_alias_over_the_view_retry_safe_and_read_back() {
    use quantick_orderflow::LaneView;
    use quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE;
    const FOLD: &str = "orderflow.tape.fold.set";
    let (mut h, _, _) = tape_split();
    let share = lane_of(h.state()).width_share;
    let directory = cockpit_gateway_on(&mut h, "tape-fold-control");
    let mut observer = connect(&directory, &options("observer", &[]));
    let mut cockpit = cockpit_client(&directory);
    assert_eq!(read_fold(h.state_mut(), &mut observer), "open");

    let candles = input(h.state(), json!({"fold": "candles"}));
    let (denied, _) = unkeyed_call(h.state_mut(), &mut observer, FOLD, candles.clone());
    assert_eq!(error_code(&denied), Some(codes::PERMISSION_DENIED));
    let (first, _) = keyed_call(
        h.state_mut(),
        &mut cockpit,
        "fold",
        FOLD,
        candles.clone(),
        "fold-key",
    );
    let (retry, _) = keyed_call(
        h.state_mut(),
        &mut cockpit,
        "fold-retry",
        FOLD,
        candles.clone(),
        "fold-key",
    );
    assert_eq!(first.outcome, retry.outcome);
    assert_eq!(success_result(&first)["fold"], "candles");
    assert_eq!(success_result(&first)["changed"], true);
    let (again, _) = unkeyed_call(h.state_mut(), &mut cockpit, FOLD, candles.clone());
    assert_eq!(success_result(&again)["changed"], false);
    assert_eq!(read_fold(h.state_mut(), &mut observer), "candles");
    assert_eq!(read_view(h.state_mut(), &mut observer), "tape", "tape only");
    assert_eq!(view_of(h.state()), LaneView::TapeOnly);
    assert_eq!(lane_of(h.state()).width_share, share);

    let left = input(h.state(), json!({"fold": "left"}));
    let (bad, _) = unkeyed_call(h.state_mut(), &mut cockpit, FOLD, left);
    assert!(error_code(&bad).is_some());

    // No refusal to meet: tape only straight to the candles alone, and back.
    let tape = input(h.state(), json!({"fold": "tape"}));
    let (moved, _) = unkeyed_call(h.state_mut(), &mut cockpit, FOLD, tape);
    assert_eq!(success_result(&moved)["changed"], true);
    assert_eq!(read_fold(h.state_mut(), &mut observer), "tape");
    assert_eq!(
        read_view(h.state_mut(), &mut observer),
        "candles",
        "the tape off"
    );
    assert!(!lane_of(h.state()).enabled);
    assert_eq!(lane_of(h.state()).width_share, share);

    let open = input(h.state(), json!({"fold": "open"}));
    let (opened, _) = unkeyed_call(h.state_mut(), &mut cockpit, FOLD, open.clone());
    assert_eq!(success_result(&opened)["changed"], true);
    assert_eq!(read_fold(h.state_mut(), &mut observer), "open");
    assert_eq!(view_of(h.state()), LaneView::Beside);
    assert_eq!(lane_of(h.state()).width_share, DEFAULT_LIVE_LANE_SHARE);
    let (again, _) = unkeyed_call(h.state_mut(), &mut cockpit, FOLD, open);
    assert_eq!(success_result(&again)["changed"], false);
}

/// Closed candles keep the view the trader left: the rail is never a window
/// the view is clamped to, so reopening at that width returns it. Their time labels
/// and jump-to-live chip leave the strip to the rail meanwhile.
#[test]
fn closed_candles_keep_their_view_and_leave_the_strip_to_their_rail() {
    use quantick_orderflow::LaneFold;
    let (mut h, _, _) = tape_split();
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    let total = pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
    // Pushed into the projection margin: room only the full candle pane has.
    pane.model.viewport.pan_pixels(-300.0, total);
    h.step();
    let before = candles_view(h.state());
    assert!(
        before.1 > (total - 1) as f32 + 1.0,
        "{before:?} past {total}"
    );
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
    let output = frame(&mut h);
    let candle_strip = (chart.left() - 100.0, chart.left());
    assert!(lane_texts(&output, egui::Rect::EVERYTHING).contains(&"» live".to_owned()));

    set_fold(h.state_mut(), LaneFold::Candles);
    for _ in 0..3 {
        h.step();
    }
    let output = frame(&mut h);
    assert_eq!(candles_view(h.state()), before, "the rail clamped the view");
    assert!(!lane_texts(&output, egui::Rect::EVERYTHING).contains(&"» live".to_owned()));
    let crowded = strip_texts(h.state(), &output, candle_strip);
    assert!(crowded.is_empty(), "{crowded:?}");

    set_fold(h.state_mut(), LaneFold::Open);
    h.step();
    assert_eq!(
        candles_view(h.state()),
        before,
        "reopening returns the view"
    );
}

/// A closed tape writes no time past the candles: the lane's labels go with the
/// lane and come back with it.
#[test]
fn a_closed_tape_leaves_the_strip_to_its_rail() {
    use quantick_orderflow::LaneFold;
    let (mut h, _, _) = tape_split();
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
    let divider = (h.state().active_tab().flow_pane.frame.lane_divider_x).unwrap();
    let output = frame(&mut h);
    let lane = strip_texts(h.state(), &output, (divider + 1.0, chart.right()));
    assert!(!lane.is_empty(), "an open tape labels its strip");

    set_fold(h.state_mut(), LaneFold::Tape);
    h.step();
    let output = frame(&mut h);
    let rail = (chart.right(), chart.right() + 100.0);
    let crowded = strip_texts(h.state(), &output, rail);
    assert!(crowded.is_empty(), "{crowded:?}");
}

/// The view is one named call away: permission-checked, safe to retry, allowed
/// from any view, read back, refused only where there is no lane at all, and it
/// is the state `orderflow.tape.fold.set` names.
#[test]
fn the_tape_view_is_named_retry_safe_refused_without_a_lane_and_read_back() {
    const VIEW: &str = "orderflow.tape.view.set";
    let (mut h, _, _) = tape_split();
    let share = lane_of(h.state()).width_share;
    let directory = cockpit_gateway_on(&mut h, "tape-view-control");
    let mut observer = connect(&directory, &options("observer", &[]));
    let mut cockpit = cockpit_client(&directory);
    assert_eq!(read_view(h.state_mut(), &mut observer), "beside");

    let tape = input(h.state(), json!({"view": "tape"}));
    let (denied, _) = unkeyed_call(h.state_mut(), &mut observer, VIEW, tape.clone());
    assert_eq!(error_code(&denied), Some(codes::PERMISSION_DENIED));
    let (first, _) = keyed_call(
        h.state_mut(),
        &mut cockpit,
        "view",
        VIEW,
        tape.clone(),
        "view-key",
    );
    let (retry, _) = keyed_call(
        h.state_mut(),
        &mut cockpit,
        "view-retry",
        VIEW,
        tape.clone(),
        "view-key",
    );
    assert_eq!(first.outcome, retry.outcome);
    assert_eq!(success_result(&first)["view"], "tape");
    assert_eq!(success_result(&first)["changed"], true);
    let (again, _) = unkeyed_call(h.state_mut(), &mut cockpit, VIEW, tape);
    assert_eq!(success_result(&again)["changed"], false);
    assert_eq!(read_view(h.state_mut(), &mut observer), "tape");
    assert_eq!(lane_of(h.state()).width_share, share);

    // From tape only straight to candles only: no view stands in the way.
    let candles = input(h.state(), json!({"view": "candles"}));
    let (moved, _) = unkeyed_call(h.state_mut(), &mut cockpit, VIEW, candles);
    assert_eq!(success_result(&moved)["changed"], true);
    assert_eq!(read_view(h.state_mut(), &mut observer), "candles");
    assert!(
        !lane_of(h.state()).enabled,
        "the view is the tape's own switch"
    );

    let open = input(h.state(), json!({"view": "open"}));
    let (bad, _) = unkeyed_call(h.state_mut(), &mut cockpit, VIEW, open);
    assert!(error_code(&bad).is_some());
    let tab_id = h.state().runtime.tabs.active_id().to_string();
    let nowhere = json!({"tab_id": tab_id, "pane_id": "424242", "view": "beside"});
    let (refused, _) = unkeyed_call(h.state_mut(), &mut cockpit, VIEW, nowhere);
    assert!(error_code(&refused).is_some(), "no pane, no lane");
    assert_eq!(read_view(h.state_mut(), &mut observer), "candles");

    assert_eq!(
        read_fold(h.state_mut(), &mut observer),
        "tape",
        "the one state"
    );
    let beside = input(h.state(), json!({"view": "beside"}));
    let (back, _) = unkeyed_call(h.state_mut(), &mut cockpit, VIEW, beside);
    assert_eq!(success_result(&back)["changed"], true);
    assert_eq!(read_view(h.state_mut(), &mut observer), "beside");
    assert_eq!(read_fold(h.state_mut(), &mut observer), "open");
    assert_eq!(
        lane_of(h.state()).width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE,
        "to beside is the default width"
    );
}

/// The selector and the call with `file` are one setting: a press files the window
/// and reads back through the call's scope, the call's filing shows on the selector
/// and outlives a double click's reset, and `auto` follows.
#[test]
fn the_tape_window_selector_and_the_filing_call_are_one_setting() {
    use quantick_chart::pane_header::HeaderControl;
    use quantick_orderflow::LaneWindow;
    let (mut h, _, _) = tape_split();
    h.state_mut().layers().maintain(false);
    let directory = cockpit_gateway_on(&mut h, "tape-window-selector");
    let mut client = cockpit_client(&directory);
    // What a double click on the tape returns to: the window filed as the asset's.
    let setting = |app: &mut QuantickApp| {
        app.active_tab_mut().tape_mut().reset_live_lane_window();
        app.active_tab().tape().live_lane_window()
    };

    let selector = header_rect(h.state(), HeaderControl::TapeWindow);
    click_at(&mut h, selector.center());
    let open = frame(&mut h);
    let row = painted_text_center(&open, "30 s").expect("the list offers the presets");
    click_at(&mut h, row);
    h.step();
    let tape = read_tape(h.state_mut(), &mut client);
    assert_eq!(tape["window_ms"], 30_000);
    assert_eq!(
        setting(h.state_mut()),
        LaneWindow::Fixed { ms: 30_000 },
        "a pick files"
    );

    let window = json!({"kind":"fixed","ms":120_000});
    let payload = input(h.state(), json!({"window": window, "file": true}));
    keyed_call(
        h.state_mut(),
        &mut client,
        "two",
        CAPABILITY,
        payload,
        "two",
    );
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.starts_with("2 min")),
        "the selector says what the call wrote: {texts:?}"
    );
    let two = LaneWindow::Fixed { ms: 120_000 };
    assert_eq!(
        setting(h.state_mut()),
        two,
        "the call files as the selector does"
    );
    let wheel = input(h.state(), json!({"window": {"kind":"fixed","ms":5_000}}));
    keyed_call(h.state_mut(), &mut client, "nav", CAPABILITY, wheel, "nav");
    assert_eq!(
        setting(h.state_mut()),
        two,
        "without `file` the call only navigates"
    );

    // Navigated to `auto` and zoomed over the filed 2 min: filing `auto` files it,
    // as the selector's pick does, judged against the setting and not the view.
    let auto = json!({"kind":"auto"});
    let zoomed = LaneWindow::Auto { zoom: 2.0 };
    (h.state_mut().active_tab_mut().tape_mut()).navigate_live_lane_window(zoomed);
    let payload = input(h.state(), json!({"window": auto, "file": true}));
    keyed_call(
        h.state_mut(),
        &mut client,
        "auto",
        CAPABILITY,
        payload,
        "auto",
    );
    let filed = || h.state().active_tab().tape().lane_window_setting();
    assert_eq!(
        filed(),
        LaneWindow::default(),
        "auto over a filed fixed files"
    );
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.starts_with("auto")),
        "auto reads the label's words: {texts:?}"
    );

    // Filed and shown, `auto` again files nothing and keeps the zoom; the
    // readback says so.
    (h.state_mut().active_tab_mut().tape_mut()).navigate_live_lane_window(zoomed);
    let payload = input(h.state(), json!({"window": auto, "file": true}));
    let (response, _) = keyed_call(
        h.state_mut(),
        &mut client,
        "again",
        CAPABILITY,
        payload,
        "again",
    );
    assert_eq!(
        h.state().active_tab().tape().live_lane_window(),
        zoomed,
        "zoom kept"
    );
    assert_eq!(
        h.state().active_tab().tape().lane_window_setting(),
        LaneWindow::default()
    );
    let window = &success_result(&response)["tape"]["window"];
    assert_eq!(window["mode"], "auto");
    assert_eq!(window["zoom"], "2", "the result reports the zoom in force");
    gateway_off(&mut h, &directory);
}

/// The bar reaches up through the side headers and takes the hand there too, the
/// headers following within the frame; a drag elsewhere on a header moves nothing.
#[test]
fn the_divider_drags_from_its_header_part_and_a_header_never_pans() {
    use quantick_chart::flow_band::SIDE_HEADER_HEIGHT_PX;
    use quantick_chart::pane_header::{HeaderControl, LayerToggle};
    let (mut h, _, _) = tape_split();
    let area = h.state().active_tab().flow_pane.frame.area.unwrap().egui();
    let divider = (h.state().active_tab().flow_pane.frame.candles_right).unwrap();
    let y = area.top() - SIDE_HEADER_HEIGHT_PX / 2.0;
    assert!(area.top() - SIDE_HEADER_HEIGHT_PX < y);

    let view = candles_view(h.state());
    let empty = egui::pos2(divider - 300.0, y);
    primary_drag(&mut h, empty, egui::pos2(divider - 200.0, y));
    assert_eq!(candles_view(h.state()), view, "a header starts no pan");
    assert_eq!(
        h.state().active_tab().flow_pane.frame.candles_right,
        Some(divider)
    );

    // The same grab through the header folds at the edge as it does on the chart.
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
    let edge = egui::pos2(chart.right() - 30.0, y);
    primary_drag(&mut h, egui::pos2(divider, y), edge);
    assert_eq!(
        view_of(h.state()),
        quantick_orderflow::LaneView::CandlesOnly
    );
    let l2 = header_rect(h.state(), HeaderControl::Layer(LayerToggle::Heatmap));
    assert!(l2.right() > divider, "one header runs the full width");
}
