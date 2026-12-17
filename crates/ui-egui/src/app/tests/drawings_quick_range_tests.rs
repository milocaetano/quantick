use super::bare_canvas::app_with_history;
use super::*;
use quantick_layers::OrderflowSwitch;

mod placement_characterization {
    use super::*;

    #[test]
    fn the_real_menu_places_at_its_captured_anchor_and_commits_one_undo() {
        let (mut app, _commands) = app_with_history(200);
        let ctx = egui::Context::default();
        run_frame(&mut app, &ctx);
        let pane = &app.active_tab().flow_pane;
        let chart = pane.frame.chart_area.unwrap().egui();
        let slot = pane.slots() - 30;
        let right = pane.frame.candles_right.unwrap_or(chart.right());
        let target = egui::pos2(
            pane.model.viewport.x_center(slot, right, pane.slots()),
            chart.center().y,
        );
        assert!(chart.contains(target));
        let expected_time = pane.series_read().anchor_time(slot as f32).unwrap();
        let undo_before = pane.drawings.undo_depth();
        run_frame_with_events(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(target),
                secondary_button(target, true),
            ],
        );
        run_frame_with_events(&mut app, &ctx, vec![secondary_button(target, false)]);
        let output = run_frame(&mut app, &ctx);
        let action = painted_text_center(&output, "Anchor VWAP here")
            .expect("actual context menu placement action");
        assert_ne!(
            action, target,
            "the menu click is not the captured chart pointer"
        );
        run_frame_with_events(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(action),
                pointer_button(action, true),
            ],
        );
        run_frame_with_events(&mut app, &ctx, vec![pointer_button(action, false)]);
        let pane = &app.active_tab().flow_pane;
        assert_eq!(pane.drawings.items().len(), 1);
        let drawing = &pane.drawings.items()[0];
        assert_eq!(drawing.tool.id(), "anchored-vwap");
        assert_eq!(drawing.points.len(), 1);
        assert_eq!(slot_of(drawing.points[0].bar), slot);
        assert_eq!(drawing.points[0].time_ms, Some(expected_time));
        assert_eq!(pane.drawings.undo_depth(), undo_before + 1);
        assert_eq!(app.surfaces.toolrail.tool(), Tool::Pointer);
        let closed = run_frame(&mut app, &ctx);
        assert!(
            !painted_text(&closed)
                .iter()
                .any(|text| text == "Anchor VWAP here")
        );
        assert!(app.active_tab_mut().flow_pane.drawings.undo());
        assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    }
}

/// The complete secondary-button flow: its ruler is temporary, an ordinary
/// chart click drops it, and its one action replaces it with the registered
/// fixed-range profile drawing.
#[test]
fn a_secondary_drag_is_temporary_until_it_is_dismissed_or_converted() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let chart = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("the first frame laid out the chart")
        .egui();
    let pane = &app.active_tab().flow_pane;
    let history_right = pane.frame.candles_right.unwrap_or(chart.right());
    let start = egui::pos2(
        pane.model
            .viewport
            .x_at_bar_position(80.5, history_right, pane.slots()),
        chart.center().y + 55.0,
    );
    let end = egui::pos2(
        pane.model
            .viewport
            .x_at_bar_position(160.5, history_right, pane.slots()),
        chart.center().y - 55.0,
    );

    drag_quick_range(&mut app, &ctx, start, end);
    assert!(
        control_quick_range(&app).is_some(),
        "releasing a secondary drag raises its profile action"
    );
    let scene = crate::control::scene_snapshot(&app);
    let semantic_action = scene
        .controls
        .iter()
        .find(|control| control.control_id == "quick_range.fixed_range_profile")
        .expect("the visible action has a stable semantic control");
    assert_eq!(
        semantic_action.capability_id.as_deref(),
        Some(crate::control::PROFILE_CAPABILITY_ID)
    );
    // Which control and capability each action names is
    // `quantick_ui_model`'s table
    // (`each_action_places_its_own_drawing_tool_through_its_own_capability`);
    // the scene publishes them, and the channel, which only arms a
    // placement, publishes as a tool.
    let channel = scene
        .controls
        .iter()
        .find(|control| control.control_id == "quick_range.parallel_channel")
        .expect("the channel button has a stable semantic control");
    assert_eq!(
        channel.capability_id, None,
        "pressing it only arms a placement; the trader's click finishes it"
    );
    assert_eq!(
        channel.role,
        quantick_control_wire::scene::SceneRoleDto::Tool
    );
    assert!(channel.availability.available);
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "the ruler is transient, not a persistent drawing"
    );

    click_chart(&mut app, &ctx, chart.left_top() + egui::vec2(24.0, 24.0));
    assert!(
        control_quick_range(&app).is_none(),
        "a chart click dismisses the temporary choice"
    );
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());

    drag_quick_range(&mut app, &ctx, start, end);
    let action = control_quick_range(&app).expect("the second range raised the same action");
    assert!(action.enabled, "both anchors resolve to market time");
    click_chart(&mut app, &ctx, action.rect.center());

    assert!(
        control_quick_range(&app).is_none(),
        "conversion consumes the temporary ruler"
    );
    let drawings = app.active_tab().flow_pane.drawings.items();
    assert_eq!(drawings.len(), 1);
    assert_eq!(drawings[0].tool.id(), quantick_drawings::frvp::TOOL_ID);
}

#[test]
fn independent_annotations_do_not_run_the_temporary_conversion_plan() {
    for (capability, version, anchors) in [
        (crate::control::PROFILE_CAPABILITY_ID, 1, 2),
        (crate::control::FIB_RETRACEMENT_CAPABILITY_ID, 1, 2),
        (crate::control::FIB_PROJECTION_CAPABILITY_ID, 1, 3),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _commands) = app_with_history(200);
        run_frame_at(&mut app, &ctx, TEST_WINDOW);
        let (_, start, end) = quick_range_ends(&app);
        drag_quick_range(&mut app, &ctx, start, end);
        assert!(control_quick_range(&app).unwrap().enabled);
        let mut points = vec![
            serde_json::json!({"time_unix_ms": 2000, "price": "100"}),
            serde_json::json!({"time_unix_ms": 3000, "price": "101"}),
        ];
        if capability != crate::control::PROFILE_CAPABILITY_ID {
            points[0]["bar_position"] = serde_json::json!("2.5");
            points[1]["bar_position"] = serde_json::json!("3.5");
        }
        if anchors == 3 {
            points.push(points[1].clone());
        }
        app.control_action(
            capability,
            version,
            quantick_control_handlers::local_invoke::ActionOrigin::Human,
            serde_json::json!({"anchors": points}),
        )
        .unwrap();
        assert_eq!(app.active_tab().drawing_pane().drawings.items().len(), 1);
        assert!(
            control_quick_range(&app).unwrap().enabled,
            "an independent annotation does not complete the temporary range"
        );
        run_frame(&mut app, &ctx);
        assert!(
            control_quick_range(&app).is_none(),
            "the normal selection reconciliation releases it next frame"
        );
    }
}

#[test]
fn quick_range_serialization_failure_keeps_range_without_refusal_toast() {
    use crate::surfaces::drawing_chrome::{DrawingChromeAsk, QuickRangeAction, QuickRangeOwner};
    use quantick_chart_interaction::quick_range::{GestureArea, GestureEligibility};
    let (mut app, _commands) = app_with_history(200);
    let pane = app.active_tab().drawing_pane();
    let owner = QuickRangeOwner {
        tab: app.runtime.tabs.active_id(),
        side: PaneSide::Flow,
        pane: pane.id,
        revision: pane.pagination_revision(),
        layout: pane.layout_id().map(|id| id.0),
    };
    let mut quick = app.surfaces.drawing_chrome.quick_range();
    quick.press(
        owner,
        egui::pos2(1.0, 1.0),
        ChartPoint::at(1.5, f64::MAX),
        GestureEligibility {
            pointer_tool: true,
            unoccluded: true,
            area: GestureArea {
                min: [0.0; 2],
                max: [100.0; 2],
            },
        },
        quantick_drawings::DrawingBand::Price,
    );
    quick.drag(
        owner,
        egui::pos2(30.0, 30.0),
        ChartPoint::at(2.5, 101.0),
        4.0,
        false,
        || {
            let tool = quantick_drawings::DrawingTool::by_id("measure").unwrap();
            quantick_drawings::NewDrawing::explicit(tool.default_style(), tool.default_payload())
        },
    );
    quick.release(owner);
    let placement = quick.convert(QuickRangeAction::Profile).unwrap();
    assert!(
        quantick_control_handlers::annotate::quick_range_input(
            placement.conversion.request(),
            quantick_control_handlers::annotate::annotated_side(placement.side),
        )
        .is_none()
    );
    app.surfaces.toast.model_state = Default::default();
    resolve_drawing_response(
        &mut app,
        DrawingChromeAsk {
            place_quick_range: Some(placement),
            ..DrawingChromeAsk::default()
        },
        Instant::now(),
    );
    assert!(app.active_tab().drawing_pane().drawings.items().is_empty());
    assert!(app.surfaces.toast.model_state.message().is_none());
    let retry = app
        .surfaces
        .drawing_chrome
        .quick_range()
        .convert(QuickRangeAction::Profile)
        .expect("serialization refusal restores the same range to Ready");
    app.surfaces
        .drawing_chrome
        .model_state
        .quick_range
        .finish_conversion(
        retry.conversion,
        quantick_chart_interaction::quick_range::conversion_plan::PlacementOutcome::InputInvalid,
    );
}

#[test]
fn quick_range_action_refusal_finishes_the_token_and_explains_the_retry() {
    use crate::surfaces::drawing_chrome::{DrawingChromeAsk, QuickRangeAction};
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, end) = quick_range_ends(&app);
    drag_quick_range(&mut app, &ctx, start, end);
    let placement = app
        .surfaces
        .drawing_chrome
        .quick_range()
        .convert(QuickRangeAction::Profile)
        .unwrap();
    app.active_tab_mut().flow_pane.rebuild_bars();
    app.surfaces.toast.model_state = Default::default();
    resolve_drawing_response(
        &mut app,
        DrawingChromeAsk {
            place_quick_range: Some(placement),
            ..DrawingChromeAsk::default()
        },
        Instant::now(),
    );
    assert!(app.active_tab().drawing_pane().drawings.items().is_empty());
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("The drawing could not be placed; the temporary range is still available.")
    );
    run_frame(&mut app, &ctx);
    assert!(
        control_quick_range(&app).is_none_or(|control| !control.enabled),
        "next reconciliation still applies the changed series revision"
    );
}

/// The range is what the pointer crossed. A secondary drag used to pan the
/// chart as well (`Response::dragged` counts every button), so the chart
/// followed the pointer, the bar under it never changed, and the profile
/// collapsed onto its first anchor.
#[test]
fn a_secondary_drag_measures_the_bars_it_crossed_without_panning() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, end) = quick_range_ends(&app);

    drag_quick_range(&mut app, &ctx, start, end);
    let (_, start_after, _) = quick_range_ends(&app);
    assert!(
        (start_after.x - start.x).abs() < 0.5,
        "a secondary drag does not pan: bar 80.5 moved from {} to {}",
        start.x,
        start_after.x
    );
    let action = control_quick_range(&app).expect("the drag raised its action");
    // One idle frame first, as the dismissal click gives the flow test above:
    // without it the press lands before the bar can take it.
    run_frame(&mut app, &ctx);
    click_chart(&mut app, &ctx, action.rect.center());

    let drawings = app.active_tab().flow_pane.drawings.items();
    assert_eq!(drawings.len(), 1);
    let bars: Vec<f32> = drawings[0].points.iter().map(|point| point.bar).collect();
    let span = bars.iter().copied().fold(f32::MIN, f32::max)
        - bars.iter().copied().fold(f32::MAX, f32::min);
    assert!(
        span >= 70.0,
        "the profile spans the eighty bars the drag crossed, not one: {bars:?}"
    );
}

/// The action bar stands where the owning pane last painted the range. A
/// layout that stops painting that pane must take the bar with it, or it
/// floats over whatever took the space and places a profile on a chart the
/// trader cannot see.
#[test]
fn hiding_the_pane_that_owns_a_range_takes_its_action_bar_away() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, end) = quick_range_ends(&app);
    drag_quick_range(&mut app, &ctx, start, end);
    assert!(control_quick_range(&app).is_some());

    app.active_tab_mut().set_layout(CanvasLayout::Time);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        control_quick_range(&app).is_none(),
        "the flow pane no longer paints the range, so no bar speaks for it"
    );
}

/// The middle button pans in its own block; the body's drag pan answered it
/// too (egui's `dragged()` counts every button), so the chart ran at twice
/// the pointer's speed. Primary-only, the middle drag follows the hand.
#[test]
fn a_middle_drag_pans_with_the_pointer_not_twice_as_far() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, _) = quick_range_ends(&app);
    let middle = |position: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(start), middle(start, true)],
    );
    for step in 1..=10_u8 {
        let position = start - egui::vec2(10.0 * f32::from(step), 0.0);
        run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(position)]);
    }
    let end = start - egui::vec2(100.0, 0.0);
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(end), middle(end, false)],
    );
    let (_, after, _) = quick_range_ends(&app);
    assert!(
        (after.x - end.x).abs() < 0.5,
        "bar 80.5 follows a 100 px middle drag to {}, not {}",
        end.x,
        after.x
    );
}

/// A right-click whose hand slips a few pixels is still a click to egui,
/// which opens the chart menu for it; the range must not start as well, or
/// the trader gets a one-bar range, its action bar and the menu at once.
#[test]
fn a_right_click_that_slips_within_the_click_distance_raises_no_range() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, _) = quick_range_ends(&app);
    let click_distance_px = ctx.options(|options| options.input_options.max_click_dist);

    drag_quick_range(
        &mut app,
        &ctx,
        start,
        start + egui::vec2(click_distance_px - 1.0, 0.0),
    );
    assert!(
        control_quick_range(&app).is_none(),
        "a slip inside egui's click distance is the context-menu gesture, not a range"
    );
}

#[test]
fn drawing_controller_registered_conversion_precedes_ordinary_deletion() {
    use crate::surfaces::drawing_chrome::QuickRangeAction;
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let (_, start, end) = quick_range_ends(&app);
    drag_quick_range(&mut app, &ctx, start, end);
    run_frame(&mut app, &ctx);
    // The same owner command the real button calls, after a real range drag.
    // Full-frame clicked conversion remains covered by the existing UI cases.
    let request = app
        .surfaces
        .drawing_chrome
        .quick_range()
        .convert(QuickRangeAction::Retracement)
        .expect("the ready range emits a conversion request");
    let mut ask = crate::surfaces::drawing_chrome::DrawingChromeAsk {
        place_quick_range: Some(request),
        ..Default::default()
    };
    ask.delete_all = true;
    resolve_drawing_response(&mut app, ask, Instant::now());
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "ordinary deletion must see the newly registered drawing"
    );
    app.active_tab_mut().flow_pane.drawings.undo();
    assert_eq!(app.active_tab().flow_pane.drawings.items().len(), 1);
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].tool.id(),
        "fib-retracement"
    );
}

/// Wiring: a Quick Range released past the newest tick bar converts to a
/// profile.
#[test]
fn a_quick_range_profile_released_past_the_newest_tick_bar_is_placed() {
    let mut h = canvas_harness();
    let total = h.state().active_tab().flow_pane.slots();
    // Room past the newest bar to release in.
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    pane.model.viewport.pan_pixels(-300.0, total);
    settled_frame(&mut h);
    let pane = &h.state().active_tab().flow_pane;
    let chart = pane
        .frame
        .chart_area
        .expect("the chart was laid out")
        .egui();
    let history_right = pane.frame.candles_right.expect("the candles were laid out");
    let x_at = |bar: f32| {
        pane.model
            .viewport
            .x_at_bar_position(bar, history_right, total)
    };
    let future = total as f32 + 8.0;
    let start = egui::pos2(x_at(150.5), chart.center().y + 55.0);
    let end = egui::pos2(x_at(future), chart.center().y - 55.0);

    let secondary = |at, down| vec![egui::Event::PointerMoved(at), secondary_button(at, down)];
    let moved = vec![egui::Event::PointerMoved(end)];
    step_with(
        &mut h,
        [secondary(start, true), moved, secondary(end, false)],
    );
    // The expanded bar's hit rectangle is learned from the frame that first
    // paints it: one frame, then its button is read before each half of the
    // click, as `click_quick_range_action` does.
    let profile = crate::surfaces::drawing_chrome::QuickRangeAction::Profile;
    h.step();
    for pressed in [true, false] {
        let at = quick_range_action(h.state(), profile).rect.center();
        step_with(&mut h, [press_at(at, pressed)]);
    }

    let drawings = h.state().active_tab().flow_pane.drawings.items();
    assert_eq!(drawings.len(), 1, "the conversion placed the profile");
}

#[test]
fn quick_range_never_starts_in_the_live_tape_lane() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    app.active_tab_mut()
        .tape_mut()
        .switch_layer(OrderflowSwitch::Tape, true);
    app.active_tab_mut().tape_mut().record_trade(&trade(201));
    app.active_tab_mut().tape_mut().flush_for_test();
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let pane = &app.active_tab().flow_pane;
    let chart = pane.frame.chart_area.unwrap().egui();
    let divider = pane.frame.lane_divider_x.expect("the tape lane is visible");
    assert!(divider < chart.right());
    let start = egui::pos2((divider + chart.right()) * 0.5, chart.center().y);
    let end = egui::pos2(divider - 80.0, chart.center().y - 55.0);
    drag_quick_range(&mut app, &ctx, start, end);
    assert!(control_quick_range(&app).is_none());
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
}

/// Shift during a held secondary drag levels the ruler, and the buy
/// modifier never trades there: the paper aim stands down while the button
/// is held, so even a primary press under Shift rests nothing.
#[test]
fn shift_levels_a_secondary_drag_and_never_rests_an_order() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame_at(&mut app, &ctx, TEST_WINDOW);
    let (_, start, end) = quick_range_ends(&app);
    let shift = egui::Modifiers::SHIFT;
    let frame = |app: &mut QuantickApp, events: Vec<egui::Event>| {
        run_frame_with_modifiers(app, &ctx, events, shift);
    };

    frame(
        &mut app,
        vec![
            egui::Event::PointerMoved(start),
            secondary_button(start, true),
        ],
    );
    frame(&mut app, vec![egui::Event::PointerMoved(end)]);
    frame(
        &mut app,
        vec![egui::Event::PointerMoved(end), secondary_button(end, false)],
    );
    let retracement = crate::surfaces::drawing_chrome::QuickRangeAction::Retracement;
    click_quick_range_action(&mut app, &ctx, retracement);
    let points = &app.active_tab().flow_pane.drawings.items()[0].points;
    assert!((points[1].bar - 160.5).abs() < 0.01, "{points:?}");
    assert_eq!(
        points[0].price, points[1].price,
        "Shift held the far end level"
    );

    // The new fib is selected; Escape clears it so the next press can open
    // a range rather than be refused under the selection.
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
    let elsewhere = end + egui::vec2(-40.0, 30.0);
    frame(
        &mut app,
        vec![
            egui::Event::PointerMoved(start),
            secondary_button(start, true),
        ],
    );
    frame(&mut app, vec![egui::Event::PointerMoved(elsewhere)]);
    assert!(
        app.surfaces.drawing_chrome.quick_range_read().held(),
        "a live range"
    );
    for pressed in [true, false] {
        frame(&mut app, vec![pointer_button(elsewhere, pressed)]);
    }
    frame(&mut app, vec![secondary_button(elsewhere, false)]);
    run_frame(&mut app, &ctx);
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "no order rests while the range is held"
    );
}
