use super::bare_canvas::{app_with_history, app_with_history_and_launch};
use super::*;

/// The repo's capability rule: an unsupported property is *absent* from
/// the inspector, never present and inert. A text note has glyphs and no
/// stroke, so a "line width" slider on its Style tab would be a control
/// that moves nothing — which reads as a broken app, not as a no-op.
/// Found by the visual pass on a real screen.
#[test]
fn the_style_tab_offers_line_width_only_to_tools_that_have_a_stroke() {
    let mut h = canvas_harness();

    let style_tab_labels = |h: &mut AppHarness| -> Vec<String> {
        (h.state_mut().surfaces.drawing_chrome)
            .edit()
            .set_inspector_tab(InspectorTab::Style);
        open_inspector(h);
        painted_text(&frame(h))
    };

    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    let with_stroke = style_tab_labels(&mut h);
    assert!(
        with_stroke.iter().any(|text| text.contains("line width")),
        "a stroked tool keeps its width slider; painted: {with_stroke:?}"
    );

    arm_drawing_from_toolbox(&mut h, "text");
    click_at(&mut h, egui::pos2(760.0, 340.0));
    assert_eq!(
        h.state()
            .active_tab()
            .flow_pane
            .drawings
            .selected()
            .and_then(|index| (h.state().active_tab().flow_pane.drawings.items())
                .get(index)
                .map(|drawing| drawing.tool.id())),
        Some("text"),
        "the note is the selection the inspector is describing"
    );
    let words_only = style_tab_labels(&mut h);
    assert!(
        !words_only.iter().any(|text| text.contains("line width")),
        "a note has no stroke to widen; painted: {words_only:?}"
    );
    assert!(
        words_only.iter().any(|text| text.contains("Style")),
        "the tab itself is still there, with the colour control"
    );
}

/// The control that shares a drawing across the tab's charts has to be
/// *findable*. It lives with the anchors, on the Coordinates tab, because
/// sharing is a statement about the anchors — and every tool has that tab.
#[test]
fn the_coordinates_tab_offers_sharing_across_charts() {
    let mut h = armed_harness("horizontal-line");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_tab(InspectorTab::Coordinates);
    open_inspector(&mut h);
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Show on all timeframes")),
        "the sharing control must be on screen, not folded away; painted: {texts:?}"
    );
}

/// The reported flicker, root cause.
///
/// The pinned inspector is a `Panel::right` laid out *before* the
/// central panel, so the frame a selection appears is the frame the
/// canvas narrows by the panel's width — and every drawing slides left
/// with it. Press on frame N (wide canvas) selects; release on frame N+1
/// (narrow canvas) hit-tests the same screen pixel, finds the drawing has
/// moved out from under it, and deselects. The panel opens and shuts in
/// two frames, forever, with the mouse standing still.
#[test]
fn a_pinned_inspector_cannot_wipe_the_selection_that_opened_it() {
    let mut h = armed_harness("trend-line");
    click_at(&mut h, egui::pos2(600.0, 400.0));
    click_at(&mut h, egui::pos2(900.0, 300.0));
    h.step();
    assert_eq!(h.state().active_tab().flow_pane.drawings.items().len(), 1);

    // Pinned, and the user has expressed the preference — the exact
    // state the report was in.
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_pinned(true);
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_pin_touched(true);
    (h.state_mut().active_tab_mut().flow_pane.drawings).select(None);
    h.step();
    let wide = ((h.state().active_tab().flow_pane.frame.chart_area)
        .expect("the canvas drew")
        .egui())
    .width();

    // Click the middle of the line: nowhere near a handle, squarely on
    // the stroke. Nothing about this gesture is marginal.
    click_at(&mut h, egui::pos2(750.0, 350.0));
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0),
        "the release must not undo the selection the press made"
    );

    let narrow = (h.state().active_tab().flow_pane.frame.chart_area)
        .expect("the canvas drew")
        .egui()
        .width();
    assert!(
        narrow < wide,
        "this proof needs the pinned panel to actually steal canvas              width: {wide} -> {narrow}"
    );

    for frame in 0..4 {
        h.step();
        assert_eq!(
            h.state().active_tab().flow_pane.drawings.selected(),
            Some(0),
            "the selection vanished {frame} frames after the click"
        );
    }
}

#[test]
fn a_press_on_the_inspector_never_grabs_the_stroke_beneath_it() {
    let mut h = canvas_harness();
    (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
    let anchor = egui::pos2(700.0, 300.0);
    click_at(&mut h, anchor);
    h.step();
    open_inspector(&mut h);

    // Automatic placement opens the panel beside the object,
    // deliberately clear of the object — so park it over the stroke by
    // hand. What this proves is pointer routing over an opaque panel, not
    // where the panel opens.
    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("placing the selected line opens its inspector");
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_moved(true);
    h.state_mut()
        .surfaces
        .drawing_chrome
        .edit()
        .set_inspector_pos(Some(egui::pos2(
            inspector.left(),
            anchor.y - inspector.height() / 2.0,
        )));
    h.step();
    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is still open");
    let line_y = anchor.y;
    let start = egui::pos2(inspector.center().x, line_y);
    assert!(
        inspector.contains(start),
        "this proof needs the inspector to cover a stroke pixel"
    );
    let before = h.state().active_tab().flow_pane.drawings.items()[0].points[0];

    drag_on(&mut h, start, egui::pos2(start.x, line_y + 100.0));

    assert_eq!(
        h.state().active_tab().flow_pane.drawings.items()[0].points[0],
        before,
        "a press on the inspector must never fall through to the chart"
    );
    assert_eq!(
        h.state().active_tab().flow_pane.gestures.drag,
        DrawingDrag::None,
        "no drawing drag may start from a press on the inspector"
    );
}

#[test]
fn a_canvas_drag_keeps_running_while_crossing_the_inspector() {
    let mut h = canvas_harness();
    (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    open_inspector(&mut h);

    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is open");
    let start = canvas_point_clear_of_inspector(&mut h, 300.0);
    assert!(
        !inspector.contains(start),
        "the gesture must begin on the open canvas"
    );
    let before = h.state().active_tab().flow_pane.drawings.items()[0].points[0];

    // The gate applies at press time only: a drag that began on the
    // canvas keeps moving the object while the pointer crosses the panel.
    drag_on(&mut h, start, inspector.center());

    assert_ne!(
        h.state().active_tab().flow_pane.drawings.items()[0].points[0].price,
        before.price,
        "continuity: the drag survives crossing the inspector"
    );
}

#[test]
fn drawing_actions_visible_without_scroll_at_360px() {
    let mut h = canvas_harness();
    (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_at(&mut h, egui::pos2(700.0, 300.0));

    open_inspector(&mut h);
    let output = frame(&mut h);
    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is open");
    assert!(
        inspector.width() >= INSPECTOR_MIN_WIDTH_PX - 1.0,
        "the inspector must respect its minimum width; got {}",
        inspector.width()
    );
    let texts = painted_text(&output);
    for label in ["Lock drawing", "Delete drawing"] {
        assert!(
            texts.iter().any(|text| text.contains(label)),
            "the named action {label:?} must be visible without scrolling; painted: {texts:?}"
        );
    }
}

#[test]
fn pinning_the_inspector_docks_it_and_frees_the_canvas() {
    let mut h = armed_harness("rectangle");
    drag_on(&mut h, egui::pos2(300.0, 300.0), egui::pos2(400.0, 380.0));
    // Let the window settle its size and position before reading rects.
    open_inspector(&mut h);
    h.step();
    h.step();
    let chart_before = (h.state().active_tab().flow_pane.frame.chart_area)
        .expect("chart laid out")
        .egui();

    let pin =
        (h.state().surfaces.drawing_chrome.inspector_pin_rect()).expect("pin button rendered");
    click_at(&mut h, pin.center());
    assert!(
        h.state().surfaces.drawing_chrome.inspector_pinned(),
        "clicking Pin docks the inspector"
    );
    h.step();
    let chart_after = (h.state().active_tab().flow_pane.frame.chart_area)
        .expect("chart laid out")
        .egui();
    assert!(
        chart_after.width() < chart_before.width(),
        "the docked inspector must be paid for by the canvas, not float over it"
    );
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.contains("Delete drawing")),
        "the docked panel still shows the named actions"
    );
}

/// The harness table tells an agent to pair `QUANTICK_DRAWING_INSPECTOR=1`
/// with the drawings demo, so the demo's own selection must not close the
/// panel the hook asked for. Reached the way a capture run reaches it:
/// captured environment input through the real constructor, not a field set.
///
/// The distinction is the whole test. `QUANTICK_DRAWING_INSPECTOR` used to
/// be read in the constructor, and when it moved to the surface's own hook
/// it landed in the pass the registry applies on the first *drawn* frame —
/// which runs after `apply_drawing_demo`, the very code that asks whether
/// the panel is open before it moves the selection. The panel then closed
/// itself and every capture pairing the two hooks photographed a chart
/// with no inspector. A test that sets the field directly cannot see that
/// order slip.
#[test]
fn the_inspector_hook_survives_the_demo_that_runs_before_it() {
    let ctx = egui::Context::default();
    let input =
        quantick_ui_model::drawing_chrome::scenario::launch_env::DrawingChromeLaunch::capture(
            |name| (name == "QUANTICK_DRAWING_INSPECTOR").then(|| "1".into()),
        );
    let (mut app, _commands) = app_with_history_and_launch(
        500,
        AppLaunch {
            drawing_chrome: input,
            ..AppLaunch::default()
        },
    );
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("hook-inspector"));
    app.surfaces
        .drawing_chrome
        .scenario(quantick_ui_model::drawing_chrome::scenario::Intent::RequestGallery(DrawingsDemo::default()));

    assert!(
        app.surfaces.drawing_chrome.inspector_open(),
        "the hook is read at launch, before any frame the demo runs in"
    );
    for _ in 0..4 {
        run_frame(&mut app, &ctx);
    }
    assert!(!demos(&app).gallery_requested(), "the demo has run");
    assert!(
        app.active_tab()
            .drawing_pane()
            .drawings
            .selected()
            .is_some(),
        "and left an object selected, which is what closes the panel"
    );
    assert!(
        app.surfaces.drawing_chrome.inspector_open(),
        "the panel the hook asked for survives the demo's own selection"
    );
}

#[test]
fn a_narrow_chart_opens_the_inspector_pinned_until_the_pin_is_touched() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    let narrow = egui::vec2(1_150.0, 900.0);
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    assert!(
        app.focused_pane()
            .frame
            .chart_area
            .is_some_and(|chart| chart.width() < INSPECTOR_AUTO_PIN_CHART_WIDTH_PX),
        "this proof needs a chart narrower than the auto-pin threshold"
    );
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_sized(&mut app, &ctx, narrow, egui::pos2(600.0, 300.0));
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    // The auto-pin is about the *panel*, and the panel now opens on
    // request: asking for it on a chart this narrow is what trips the
    // rule, because a 320 px floating window has nowhere to go here.
    app.surfaces.drawing_chrome.edit().set_inspector_open(true);
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    assert!(
        app.surfaces.drawing_chrome.inspector_pinned(),
        "opening the panel on a narrow chart opens it pinned"
    );

    // The user unpins: their preference holds from here on.
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    let pin = app
        .surfaces
        .drawing_chrome
        .inspector_pin_rect()
        .expect("the panel renders its pin");
    click_sized(&mut app, &ctx, narrow, pin.center());
    assert!(
        !app.surfaces.drawing_chrome.inspector_pinned(),
        "the pin toggles the panel off"
    );
    assert!(
        app.surfaces.drawing_chrome.inspector_pin_touched(),
        "the preference is recorded"
    );

    // Unpinning with the same selection must recompute placement — not
    // fall back to the fixed default corner (the pinned host claimed the
    // selection each frame, so the floating host has to re-place it).
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    run_sized_frame(&mut app, &ctx, narrow, Vec::new());
    let floating = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("unpinning reopens the floating inspector");
    assert_ne!(
        floating.min, DRAWING_INSPECTOR_DEFAULT_POSITION,
        "the reopened window must be placed, not parked at the default"
    );
    // The selected line's anchor bbox (anchor ± select radius).
    let bbox = egui::Rect::from_center_size(egui::pos2(600.0, 300.0), egui::vec2(24.0, 24.0));
    assert!(
        !floating.intersects(bbox),
        "the reopened window sits beside the selected object: {floating:?}"
    );
}

/// A remembered position is what the trader did, not a promise the screen
/// can still keep. Restored onto a window too small for it — the laptop
/// after the desk monitor — the popup is repaired into the chart rather
/// than obeyed off the side of it.
///
/// Through the file, because that is the path the claim is about, and
/// because the second half of it can only be checked there: the repair is
/// for *drawing*. The point the trader parked survives it, so plugging the
/// big monitor back in brings the popup back to where they left it instead
/// of to wherever the small screen could fit it.
#[test]
fn a_position_that_no_longer_fits_is_repaired_for_drawing_and_kept_in_the_file() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("popup-clamp"));
    // The auto-pin owns a chart this narrow until the trader touches the
    // pin; this test is about the floating window, so say they have.
    app.surfaces
        .drawing_chrome
        .edit()
        .set_inspector_pin_touched(true);
    run_sized_frame(&mut app, &ctx, MIN_WINDOW, Vec::new());
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_sized(&mut app, &ctx, MIN_WINDOW, egui::pos2(500.0, 300.0));
    run_sized_frame(&mut app, &ctx, MIN_WINDOW, Vec::new());

    // A workspace written on a much larger monitor.
    let parked = [2_400.0, 1_500.0];
    app.restore_workspace(ui_state::Workspace::new(
        true,
        None,
        0,
        Vec::new(),
        Some(chrome_with_popup_at(Some(parked))),
    ));
    app.surfaces.drawing_chrome.edit().set_inspector_open(true);
    run_sized_frame(&mut app, &ctx, MIN_WINDOW, Vec::new());
    run_sized_frame(&mut app, &ctx, MIN_WINDOW, Vec::new());

    let chart = app
        .active_tab()
        .drawing_pane()
        .frame
        .chart_area
        .expect("the pane has been laid out")
        .egui();
    let popup = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the properties popup is open");
    assert!(
        chart.contains(popup.min),
        "the popup draws inside the chart, not at yesterday's monitor: \
             {popup:?} against {chart:?}"
    );
    assert_eq!(
        app.surfaces.drawing_chrome.remembered_inspector_position(),
        Some(parked),
        "and the point the trader parked is not eaten by the repair — the \
             desk monitor gets it back"
    );
}

#[test]
fn hovering_the_inspector_sets_no_chart_cursor() {
    let mut h = canvas_harness();
    (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    open_inspector(&mut h);

    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is open");
    // Parked over the stroke by hand: automatic placement now clears the
    // object on purpose, and this proof needs the overlap.
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_moved(true);
    h.state_mut()
        .surfaces
        .drawing_chrome
        .edit()
        .set_inspector_pos(Some(egui::pos2(
            inspector.left(),
            300.0 - inspector.height() / 2.0,
        )));
    h.step();
    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is still open");
    // Over the inspector AND over the selected line's stroke: without
    // the chrome gate this hover would show a Move cursor.
    let hover = egui::pos2(inspector.center().x, 300.0);
    assert!(inspector.contains(hover));
    let output = frame_with(&mut h, vec![egui::Event::PointerMoved(hover)]);
    assert!(
        !matches!(
            output.platform_output.cursor_icon,
            egui::CursorIcon::Move | egui::CursorIcon::ResizeNwSe | egui::CursorIcon::NotAllowed
        ),
        "the chart must not read a hover through the inspector; got {:?}",
        output.platform_output.cursor_icon
    );
}

#[test]
fn the_object_manager_opens_beside_the_rail() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let objects = app
        .surfaces
        .toolrail
        .objects_button_rect()
        .expect("the rail shows the Objects entry");
    click_chart(&mut app, &ctx, objects.center());
    assert!(app.surfaces.drawing_chrome.manager_open());
    run_frame(&mut app, &ctx);

    let manager = ctx
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_manager")))
        .expect("the manager is open");
    let chart = app
        .focused_pane()
        .frame
        .chart_area
        .expect("chart laid out")
        .egui();
    // Default dock is Left: the manager opens one gap inboard of the
    // rail's inner edge, aligned with its leading (top) end.
    assert!(
        (manager.left() - (chart.left() + DRAWING_MANAGER_GAP_PX)).abs() < 1.0,
        "manager left edge: {} vs chart {}",
        manager.left(),
        chart.left()
    );
    assert!(
        (manager.top() - (chart.top() + DRAWING_MANAGER_GAP_PX)).abs() < 1.0,
        "manager top edge: {} vs chart {}",
        manager.top(),
        chart.top()
    );
}

#[test]
fn rectangle_anchor_resizes_while_the_settings_window_stays_non_modal() {
    let mut h = armed_harness("rectangle");
    let first_anchor = egui::pos2(620.0, 300.0);
    let second_anchor = egui::pos2(800.0, 450.0);
    drag_on(&mut h, first_anchor, second_anchor);
    let before = h.state().active_tab().flow_pane.drawings.items()[0]
        .points
        .clone();
    let viewport_before = (h.state().active_tab().flow_pane.model.viewport)
        .right_edge_bar(h.state().active_tab().flow_pane.slots());

    open_inspector(&mut h);
    let inspector = painted_text(&frame(&mut h));
    assert!(
        inspector
            .iter()
            .any(|text| text.contains("Rectangle settings")),
        "the settings window must be visible before the resize gesture"
    );
    // It opens beside the rectangle, never on it, even though its
    // drawn width is not the one the first placement assumed.
    let panel = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is open");
    let drawn = egui::Rect::from_two_pos(first_anchor, second_anchor);
    assert!(
        !panel.intersects(drawn),
        "the panel must not cover the drawing it configures: {panel:?} vs {drawn:?}"
    );
    let chart = (h.state().active_tab().flow_pane.frame.chart_area)
        .expect("laid out")
        .egui();
    assert!(
        chart.contains_rect(panel),
        "and stays inside the chart pane, never over the axes: {panel:?} vs {chart:?}"
    );

    drag_on(&mut h, first_anchor, egui::pos2(560.0, 240.0));
    let after = &h.state().active_tab().flow_pane.drawings.items()[0].points;

    assert_ne!(after[0], before[0], "the dragged corner must move");
    assert_eq!(
        after[1], before[1],
        "resizing one corner must leave the opposite corner fixed"
    );
    assert_eq!(
        (h.state().active_tab().flow_pane.model.viewport)
            .right_edge_bar(h.state().active_tab().flow_pane.slots()),
        viewport_before,
        "resizing a drawing must not pan the chart"
    );
    assert_eq!(
        h.state().active_tab().flow_pane.gestures.drag,
        DrawingDrag::None
    );
    assert!(
        painted_text(&frame(&mut h))
            .iter()
            .any(|text| text.contains("Rectangle settings")),
        "the non-modal settings window remains usable after resizing"
    );
}

#[test]
fn the_fib_inspector_mounts_its_level_editor_tab() {
    let mut h = armed_harness("fib-retracement");
    drag_on(&mut h, egui::pos2(600.0, 250.0), egui::pos2(900.0, 400.0));
    assert_eq!(h.state().active_tab().flow_pane.drawings.items().len(), 1);

    open_inspector(&mut h);
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.contains("Levels")),
        "the tool-owned tab is offered by name; painted: {texts:?}"
    );

    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .set_inspector_tab(InspectorTab::Extra);
    h.step();
    // The level editor is taller than the window. Everything in it must
    // still be *reachable* — which is what the panel's scroll is for, and
    // what a silent cut at the window edge used to deny.
    let inspector = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("the inspector is open");
    let over = inspector.center();
    let mut texts = painted_text(&frame(&mut h));
    for _ in 0..12 {
        if texts.iter().any(|text| text.contains("log scale")) {
            break;
        }
        texts = painted_text(&frame_with(
            &mut h,
            vec![
                egui::Event::PointerMoved(over),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -120.0),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        ));
    }
    for label in ["band opacity", "log scale"] {
        assert!(
            texts.iter().any(|text| text.contains(label)),
            "the level editor must show {label:?}; painted: {texts:?}"
        );
    }
}

/// The other half of the same root cause: an edit committed against
/// whatever had focus when the gesture settled, not against the pane it
/// was captured on. Focus moves legitimately — clicking the other chart —
/// so the baseline has to carry its own owner.
#[test]
fn an_inspector_edit_commits_on_the_pane_it_started_on() {
    let (mut h, _commands) = split_harness(200);

    // A mark kept to each pane, so an index means something on both. The
    // rail is one, the panes are two: each click lands on the pane under
    // the cursor and stays out of the other's.
    for side in [PaneSide::Time(0), PaneSide::Flow] {
        (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
        let point = pane_point(h.state(), side);
        click_at(&mut h, point);
        assert_eq!(
            h.state().active_tab().pane(side).drawings.items().len(),
            1,
            "the click landed on {side:?}, and only once"
        );
        set_scope_on(h.state_mut(), side, DrawingScope::ThisChart);
    }
    assert_eq!(
        (h.state().active_tab().pane(PaneSide::Time(0)).drawings)
            .items()
            .len(),
        1,
        "placing on the flow pane added nothing to the time pane"
    );
    h.step();
    let time_depth = (h.state().active_tab().pane(PaneSide::Time(0)).drawings).undo_depth();
    let flow_depth = h.state().active_tab().flow_pane.drawings.undo_depth();

    // An edit begun on the time pane: the baseline, then a real change to
    // the object (the store records an entry only if something moved).
    let before = (h.state().active_tab().pane(PaneSide::Time(0)).drawings).items()[0].clone();
    let tab_id = h.state().runtime.tabs.active_id();
    (h.state_mut().surfaces.drawing_chrome)
        .edit()
        .open_edit_gesture(tab_id, PaneSide::Time(0), 0, before);
    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0)))
        .drawings
        .select(Some(0));
    ((h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0)))
        .drawings
        .selected_mut())
    .expect("the time pane's mark")
    .style
    .width_px = MAX_DRAWING_WIDTH_PX;
    // ...that settles after focus has moved to the chart beside it.
    let point = pane_point(h.state(), PaneSide::Flow);
    click_at(&mut h, point);
    assert_eq!(h.state().active_tab().focused_side(), PaneSide::Flow);
    // No hand on the commit: the chrome notices that pointer and keyboard
    // have let go, hands the baseline back through its response, and the
    // host records it against the pane the edit named.
    h.step();

    assert_eq!(
        (h.state().active_tab().pane(PaneSide::Time(0)).drawings).undo_depth(),
        time_depth + 1,
        "the entry lands on the pane the edit started on"
    );
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.undo_depth(),
        flow_depth,
        "and never on the one that happened to take focus"
    );
}
