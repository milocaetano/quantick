use super::bare_canvas::bare_app_with_history;
use super::*;
use crate::drawings::StyleColor32;
use crate::theme;

/// The bar a *click* raises — the row of icons beside the object, the
/// first surface a trader meets and the one they drag aside when it
/// covers the price action they are reading.
///
/// It used to snap back to the next object, which handed the covered
/// chart straight back, once per click, with no way to answer it once.
/// The rule is `bar_state`'s; this proves a real grip drag, a real second
/// selection and the grip's double-click reach it.
#[test]
fn a_parked_context_bar_greets_the_next_drawing_too() {
    let mut h = canvas_harness();
    let avwap = place_drawing(&mut h, "anchored-vwap", &[egui::pos2(500.0, 300.0)]);
    let profile = [egui::pos2(700.0, 300.0), egui::pos2(820.0, 420.0)];
    let profile = place_drawing(&mut h, "fixed-range-profile", &profile);

    // A finished object with the tool disarmed is what a trader has in
    // hand when they reach for the bar.
    let app = h.state_mut();
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(Some(avwap));
    h.run_steps(2);
    let bar = (h.state().surfaces.drawing_chrome.context_bar_rect())
        .expect("the selection raised the bar");
    let grip = egui::pos2(bar.left() + 8.0, bar.center().y);
    drag_on(&mut h, grip, grip + egui::vec2(-180.0, 200.0));
    h.step();
    let app = h.state_mut();
    let parked = app
        .surfaces
        .drawing_chrome
        .context_bar_rect()
        .expect("still up")
        .min;

    app.drawing_pane_mut().drawings.select(Some(profile));
    // The mirror is written only when the bar actually draws, and none of
    // the host's early returns clear it — so a stale value would answer
    // for a bar that stopped appearing, which is the regression this test
    // exists to catch. Blank it and let the frame fill it in.
    app.surfaces.drawing_chrome.edit().forget_context_bar_rect();
    h.run_steps(2);
    assert_eq!(
        (h.state().surfaces.drawing_chrome.context_bar_rect())
            .expect("the next object raises it too")
            .min,
        parked,
        "the bar stays where the hand put it, on the next object too"
    );

    // …and the way back is still one gesture on the same grip.
    // Far enough after the last click that egui reads the pair below as a
    // double and not the tail of a triple: it counts a third click inside
    // twice `max_double_click_delay`. Both halves come off egui rather
    // than a literal — the harness clock advances by `predicted_dt` a
    // frame, since kittest sends no `time` — so a change to
    // either default moves this wait with it instead of turning the test
    // into a puzzle about a double-click that stopped registering.
    let ctx = &h.ctx;
    let seconds = ctx.options(|options| 2.0 * options.input_options.max_double_click_delay);
    let dt = f64::from(ctx.input(|input| input.predicted_dt));
    h.run_steps((seconds / dt).ceil() as usize + 2);
    let bar = h.state().surfaces.drawing_chrome.context_bar_rect();
    let bar = bar.expect("still up");
    let grip = egui::pos2(bar.left() + 8.0, bar.center().y);
    // The hand reaches the grip before it clicks. The drag above left the
    // pointer where it ended, and egui hit-tests a press against the last
    // frame's layers: a tooltip raised there (the status bar's rises over a
    // bar parked low) would take a press that teleports in.
    let mut double = press_at(grip, true);
    double.extend([false, true, false].map(|pressed| pointer_button(grip, pressed)));
    step_with(&mut h, [vec![egui::Event::PointerMoved(grip)], double]);
    edit_chrome(h.state_mut()).forget_context_bar_rect();
    h.step();
    assert_eq!(
        (h.state().surfaces.drawing_chrome.context_bar()).manual_position(),
        None,
        "the double-click hands placement back to the rule"
    );
}

/// The way back is a decision too. Double-clicking the title bar hands the
/// popup back to automatic placement, and that has to reach the file —
/// otherwise the next launch returns the position the trader just gave up.
#[test]
fn giving_the_placement_back_is_saved_as_well() {
    let mut h = canvas_harness();
    with_a_saved_workspace(&mut h, "popup-reset");
    place_drawing(&mut h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);
    park_the_popup(&mut h, egui::vec2(120.0, 90.0));
    assert!(
        ui_state::load(h.state().runtime.workspace.files.ui_state_path())
            .chrome
            .is_some_and(|chrome| chrome.inspector_position.is_some()),
        "the parked position is on disk before the reset"
    );

    let popup = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
        .expect("still open");
    // egui 0.34 (#7817) pairs a click with the last one anywhere: wait until
    // the clicks that opened the popup can no longer make this a triple.
    let seconds = h
        .ctx
        .options(|options| 2.0 * options.input_options.max_double_click_delay);
    for _ in 0..(seconds / f64::from(h.ctx.input(|input| input.predicted_dt))).ceil() as usize {
        h.step();
    }
    let grip = egui::pos2(popup.left() + 60.0, popup.top() + 14.0);
    step_events(
        &mut h,
        vec![
            egui::Event::PointerMoved(grip),
            pointer_button(grip, true),
            pointer_button(grip, false),
            pointer_button(grip, true),
            pointer_button(grip, false),
        ],
    );
    h.step();

    assert_eq!(
        ui_state::load(h.state().runtime.workspace.files.ui_state_path())
            .chrome
            .expect("the chrome is still recorded")
            .inspector_position,
        None,
        "the file forgets the position the trader discarded"
    );
    let _ = std::fs::remove_file(h.state().runtime.workspace.files.ui_state_path());
}

/// The headline of this change: clicking a drawing must not throw a
/// 320 px panel over the chart. It raises the strip, and nothing else.
#[test]
fn selecting_a_drawing_raises_the_context_bar_not_the_panel() {
    let (mut app, _commands) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 300.0));
    let texts = painted_text(&run_frame(&mut app, &ctx));

    assert_eq!(app.active_tab().flow_pane.drawings.selected(), Some(0));
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "the selection raises the context bar"
    );
    for absent in ["Horizontal line settings", "Delete drawing", "Style"] {
        assert!(
            !texts.iter().any(|text| text.contains(absent)),
            "the panel must stay shut until it is asked for; found {absent:?}"
        );
    }
    assert!(
        ctx.memory(|memory| memory.area_rect(egui::Id::unique("drawing_inspector")))
            .is_none(),
        "no inspector window exists before the gear is pressed"
    );
}

/// The thing the whole change is for: recolouring a drawing without a
/// panel. Swatch, click, done — and it lands as one undo entry, not one
/// per frame the popover was open.
#[test]
fn the_bar_recolours_a_drawing_in_two_clicks() {
    let (mut app, _commands) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 300.0));
    run_frame(&mut app, &ctx);
    let before = app.active_tab().flow_pane.drawings.items()[0]
        .style
        .color32();
    let undo_before = app.active_tab().flow_pane.drawings.undo_depth();

    let swatch = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .color_rect()
        .expect("the bar renders its colour slot");
    click_chart(&mut app, &ctx, swatch.center());
    run_frame(&mut app, &ctx);

    // The palette's fourth entry is BUY — "this is the buy zone" is the
    // reason a level gets recoloured at all.
    let buy = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .swatch_rect(3)
        .expect("the palette opened under the slot");
    click_chart(&mut app, &ctx, buy.center());
    run_frame(&mut app, &ctx);

    let after = app.active_tab().flow_pane.drawings.items()[0]
        .style
        .color32();
    assert_ne!(after, before, "the swatch has to reach the object");
    assert_eq!(after, theme::BUY);
    assert_eq!(
        app.active_tab().flow_pane.drawings.undo_depth(),
        undo_before + 1,
        "one colour change is one undo entry"
    );
    assert_eq!(
        app.active_tab().flow_pane.drawings.selected(),
        Some(0),
        "styling an object never costs the selection"
    );
}

/// …and the gear is the one door to the panel, which is what makes the
/// `open_inspector` shortcut the rest of these tests use legitimate.
#[test]
fn the_gear_on_the_context_bar_opens_the_inspector() {
    let (mut app, _commands) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 300.0));
    run_frame(&mut app, &ctx);
    let gear = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .gear_rect()
        .expect("the bar rendered its gear");
    click_chart(&mut app, &ctx, gear.center());
    run_frame(&mut app, &ctx);

    assert!(
        app.surfaces.drawing_chrome.inspector_open(),
        "the gear opens the panel"
    );
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Horizontal line settings")),
        "…and the panel that opens is the one that always existed; painted: {texts:?}"
    );
}

/// Sharing is a frequent view action, so it belongs beside Hide rather than
/// behind the inspector. The real context-bar button must take the selected
/// drawing there and back without opening another surface.
#[test]
fn the_context_bar_shares_a_drawing_across_charts_in_one_click() {
    let (mut app, _commands) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 300.0));
    run_frame(&mut app, &ctx);

    let sharing = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .sharing_rect()
        .expect("a shareable drawing renders the all-charts button");
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].scope,
        DrawingScope::ThisChart,
        "a new drawing is kept to its chart"
    );
    click_chart(&mut app, &ctx, sharing.center());
    run_frame(&mut app, &ctx);

    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].scope,
        DrawingScope::AllCharts
    );
    assert!(
        !app.surfaces.drawing_chrome.inspector_open(),
        "the quick action must not open the inspector"
    );

    let sharing = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .sharing_rect()
        .expect("the active all-charts button remains available");
    click_chart(&mut app, &ctx, sharing.center());
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].scope,
        DrawingScope::ThisChart
    );
}

/// The locked delete confirm row widens the floating bar beyond its icon-only
/// size; the stored bar rect must cover the rendered Area so both "Keep" and
/// "Delete anyway" stay owned by the bar instead of dismissing it.
#[test]
fn locked_rectangle_confirm_row_keeps_and_deletes_without_dismissing() {
    let mut h = canvas_harness();
    let idx = place_drawing(
        &mut h,
        "rectangle",
        &[egui::pos2(500.0, 250.0), egui::pos2(700.0, 350.0)],
    );
    let flow = &mut h.state_mut().active_tab_mut().flow_pane.drawings;
    flow.select(Some(idx));
    flow.set_selected_locked(true);
    h.run_steps(2);
    let trash = |h: &mut AppHarness| {
        let out = frame(h);
        let bar = h
            .state()
            .surfaces
            .drawing_chrome
            .context_bar()
            .last_rect()
            .expect("bar shown");
        painted_texts_at(&out)
            .into_iter()
            .find_map(|(t, p)| {
                (t.contains(egui_phosphor::regular::TRASH_SIMPLE) && bar.contains(p)).then_some(p)
            })
            .expect("trash icon inside bar")
    };
    let ask_trash = |h: &mut AppHarness| {
        let pos = trash(h);
        click_at(h, pos);
        h.run_steps(2);
        frame(h)
    };
    let out = ask_trash(&mut h);
    let bar = h
        .state()
        .surfaces
        .drawing_chrome
        .context_bar()
        .last_rect()
        .expect("confirm bar");
    let keep = painted_text_center(&out, "Keep").expect("Keep painted");
    let del = painted_text_center(&out, "Delete anyway").expect("Delete anyway painted");
    assert!(
        bar.contains(keep) && bar.contains(del),
        "[{keep:?}, {del:?}] outside {bar:?}"
    );
    click_at(&mut h, keep);
    h.run_steps(2);
    assert!(!h.state().surfaces.drawing_chrome.delete_confirm());
    assert_eq!(h.state().active_tab().flow_pane.drawings.items().len(), 1);
    assert!(
        h.state()
            .surfaces
            .drawing_chrome
            .context_bar()
            .last_rect()
            .is_some()
    );
    let out = ask_trash(&mut h);
    click_at(
        &mut h,
        painted_text_center(&out, "Delete anyway").expect("Delete anyway painted"),
    );
    h.run_steps(2);
    assert!(h.state().active_tab().flow_pane.drawings.items().is_empty());
}
