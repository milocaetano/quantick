//! The time strip carries one cursor at a time, and its double-click resets
//! the spacing of the axis it sits under.
use super::*;
use quantick_chart_interaction::viewport::DEFAULT_PX_PER_BAR;

fn strip_app() -> (AppHarness, egui::Rect, egui::Rect) {
    strip_app_with(AppLaunch::default())
}

fn strip_app_with(launch: AppLaunch) -> (AppHarness, egui::Rect, egui::Rect) {
    let (mut app, _commands) = app_with_history_and_launch(50, launch);
    app.surfaces.toolrail.arm(crate::toolrail::Tool::Crosshair);
    let mut h = pinned_harness(app, TEST_WINDOW);
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    let history = pane
        .frame
        .time_strip
        .expect("the draw published the strip")
        .egui();
    let chart = pane.frame.chart_area.expect("the canvas laid out").egui();
    let lane = egui::Rect::from_min_max(
        egui::pos2(history.right(), history.top()),
        egui::pos2(chart.right(), history.bottom()),
    );
    assert!(lane.width() > 20.0, "the flow pane shows its tape strip");
    (h, history, lane)
}

/// Two frames with the pointer at `at`; the last one is `h.output()`.
fn hover(h: &mut AppHarness, at: egui::Pos2) {
    step_with(
        h,
        std::iter::repeat_n(vec![egui::Event::PointerMoved(at)], 2),
    );
}

#[test]
fn hovering_either_time_strip_shows_only_the_resize_arrow() {
    let (mut h, history, lane) = strip_app();
    let in_chart = history.center() - egui::vec2(0.0, 60.0);
    hover(&mut h, in_chart);
    assert!(
        h.state().active_tab().flow_pane.hover_pos.is_some(),
        "the armed crosshair follows the pointer over the candles"
    );
    for at in [history.center(), lane.center()] {
        hover(&mut h, at);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal,
            "{at:?}"
        );
        assert_eq!(
            h.state().active_tab().flow_pane.hover_pos,
            None,
            "no painted crosshair beside the arrow at {at:?}"
        );
    }
}

#[test]
fn holding_the_time_strip_swaps_the_arrow_for_the_crosshair() {
    let (mut h, history, lane) = strip_app();
    for at in [history.center(), lane.center()] {
        hover(&mut h, at);
        step_with(&mut h, [vec![pointer_button(at, true)], vec![]]);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::Crosshair,
            "{at:?}"
        );
        assert_eq!(h.state().active_tab().flow_pane.hover_pos, None);
        let moved = at + egui::vec2(12.0, 0.0);
        step_with(&mut h, [vec![egui::Event::PointerMoved(moved)]]);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::Crosshair
        );
        step_with(&mut h, [vec![pointer_button(moved, false)]]);
        hover(&mut h, at);
        assert_eq!(
            h.output().platform_output.cursor_icon,
            egui::CursorIcon::ResizeHorizontal
        );
    }
}

#[test]
fn double_clicking_the_time_strip_resets_the_bar_spacing() {
    let (mut h, history, _) = strip_app();
    let viewport = &mut h.state_mut().active_tab_mut().flow_pane.model.viewport;
    viewport.set_px_per_bar(3.0 * DEFAULT_PX_PER_BAR);
    h.step();
    click_at(&mut h, history.center());
    click_at(&mut h, history.center());
    h.step();
    let viewport = &h.state().active_tab().flow_pane.model.viewport;
    assert_eq!(viewport.px_per_bar(), DEFAULT_PX_PER_BAR);
}

#[test]
fn double_clicking_the_tape_strip_resets_the_lane_window_only() {
    let (mut h, _, lane) = strip_app();
    let default = h.state().active_tab().tape().live_lane_window();
    let at = lane.center();
    let wheel = egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 240.0),
        modifiers: egui::Modifiers::NONE,
    };
    step_with(&mut h, [vec![egui::Event::PointerMoved(at), wheel]]);
    h.step();
    let app = h.state();
    assert_ne!(
        app.active_tab().tape().live_lane_window(),
        default,
        "the wheel zoomed the tape"
    );
    let spacing = app.active_tab().flow_pane.model.viewport.px_per_bar();
    click_at(&mut h, at);
    click_at(&mut h, at);
    h.step();
    let app = h.state();
    assert_eq!(app.active_tab().tape().live_lane_window(), default);
    assert_eq!(
        app.active_tab().flow_pane.model.viewport.px_per_bar(),
        spacing,
        "the tape strip never resets the candles"
    );
}

#[test]
fn a_secondary_press_on_the_strip_keeps_the_resize_arrow() {
    let (mut h, history, _) = strip_app();
    let at = history.center();
    hover(&mut h, at);
    let press = egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    step_with(&mut h, [vec![press], vec![]]);
    assert_eq!(
        h.output().platform_output.cursor_icon,
        egui::CursorIcon::ResizeHorizontal,
        "the context menu's press is not a primary hold"
    );
}

#[test]
fn a_held_drag_that_leaves_the_strip_never_shows_two_crosshairs() {
    let (mut h, history, _) = strip_app();
    let at = history.center();
    hover(&mut h, at);
    step_with(&mut h, [vec![pointer_button(at, true)]]);
    for step in 1..=4 {
        let to = at - egui::vec2(0.0, 40.0 * step as f32);
        step_with(&mut h, [vec![egui::Event::PointerMoved(to)]]);
        let os_crosshair = h.output().platform_output.cursor_icon == egui::CursorIcon::Crosshair;
        let painted = h.state().active_tab().flow_pane.hover_pos.is_some();
        assert!(
            os_crosshair != painted,
            "exactly one crosshair at step {step}: os {os_crosshair}, painted {painted}"
        );
    }
}

#[test]
fn the_jump_to_live_chip_shows_only_its_hand() {
    let (mut h, history, _) = strip_app();
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    let slots = pane.slots();
    pane.model.viewport.pan_pixels(200.0, slots);
    h.run_steps(2);
    // The chip where the frame painted it: its label, centred on the chip.
    let chip = (h.output().shapes.iter())
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "» live" => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("panned into history, the strip offers the way back");
    assert!(history.contains_rect(chip), "the chip sits on the strip");
    hover(&mut h, chip.center());
    assert_eq!(
        h.output().platform_output.cursor_icon,
        egui::CursorIcon::PointingHand
    );
    assert_eq!(h.state().active_tab().flow_pane.hover_pos, None);
}

#[test]
fn the_double_click_returns_to_the_spacing_a_launch_hook_opened_on() {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[("QUANTICK_CANDLE_WIDTH", "20")]),
        ..AppLaunch::default()
    };
    let (mut h, history, _) = strip_app_with(launch);
    let viewport = &mut h.state_mut().active_tab_mut().flow_pane.model.viewport;
    assert_eq!(viewport.px_per_bar(), 20.0);
    viewport.zoom(0.5);
    click_at(&mut h, history.center());
    click_at(&mut h, history.center());
    h.step();
    let viewport = &h.state().active_tab().flow_pane.model.viewport;
    assert_eq!(viewport.px_per_bar(), 20.0);
}
