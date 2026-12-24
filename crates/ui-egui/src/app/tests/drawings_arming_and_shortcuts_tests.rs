use super::bare_canvas::bare_app_with_history;
use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;

/// A drawing tool takes the *primary button*, never the chart.
///
/// Arming one used to return early from the whole navigation pass, so the
/// trader could not zoom, pan or resize anything while annotating (audit
/// S2) — and carrying that shape into the panes would have multiplied it
/// by every pane on screen.
#[test]
fn an_armed_tool_leaves_the_chart_navigable() {
    let (mut app, _cmd_rx) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    let flow = add_pane_indicator(&mut app, "cvd", (0..200).map(f64::from).collect());
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));

    // The wheel over the pane's own axis still zooms that axis.
    let (lo, hi) = pane_range(&app, flow);
    let over = pane_gutter(&app, 0).center();
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::PointerMoved(over),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 120.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let (zoomed_lo, zoomed_hi) = pane_range(&app, flow);
    assert!(
        zoomed_hi - zoomed_lo < hi - lo,
        "an armed tool must not deafen the pane's axis: {lo}..{hi} -> \
             {zoomed_lo}..{zoomed_hi}"
    );

    // And the wheel over the candles still zooms time.
    let width = app.active_tab().flow_pane.model.viewport.candle_width();
    let over_candles = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .expect("a frame has been drawn")
        .egui()
        .center();
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::PointerMoved(over_candles),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 120.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(
        app.active_tab().flow_pane.model.viewport.candle_width() > width,
        "the candles still zoom while a tool is armed"
    );
}

/// The chevron that collapses a pane still beats an armed tool. egui hands
/// an overlap to the last registrant and the chevron registers last — but
/// the drawing path reads the raw pointer, so it has to honour that order
/// itself or arming a tool silently kills the control.
#[test]
fn the_pane_chevron_still_wins_its_pixels_with_a_tool_armed() {
    let (mut app, _cmd_rx) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    let flow = add_pane_indicator(&mut app, "cvd", (0..200).map(f64::from).collect());
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));

    let body = pane_body(&app, 0);
    let chevron = crate::indicators::pane_disclosure_rect(body, false).center();
    click_chart(&mut app, &ctx, chevron);

    let sizing = app
        .active_tab()
        .flow_pane
        .indicators
        .all()
        .iter()
        .find(|view| view.slot == flow)
        .expect("the pane is still there")
        .sizing;
    assert_eq!(
        sizing,
        quantick_chart::indicator_views::PaneSizing::Collapsed
    );
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "the chevron is chrome, not canvas"
    );
}

/// The rows the manager builds from a real mark list, in order and by id,
/// emit the action of the mark at THAT row; the headless router then applies
/// them to the marks (eye, lock and z-order per row).
#[test]
fn manager_rows_reach_the_marks_they_name_through_the_headless_router() {
    use quantick_chart_interaction::pane::ObjectAction as Act;
    use quantick_drawings::gesture::BandLabel;
    let mut desk = quantick_ui_model::testkit::Desk::new(Instant::now())
        .with_marks("horizontal-line", &[250.0, 350.0]);
    let ids = [0, 1].map(|index| desk.marks().items()[index].id);
    let rows = quantick_ui_model::pane_menu::object_facts(desk.marks(), |_| BandLabel::Price);
    let ctx = egui::Context::default();
    let frame = |events: Vec<egui::Event>| {
        let mut out = Vec::new();
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.test_pass(input, |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                for row in &rows {
                    out.push(crate::surfaces::drawing_chrome::object_row::object_row(
                        ui, row,
                    ));
                }
            });
        });
        out
    };
    frame(vec![]);
    let painted = frame(vec![]);
    let clicks = [
        (0, "Eye", Act::ToggleHidden(ids[0])),
        (1, "Lock", Act::ToggleLocked(ids[1])),
        (0, "Front", Act::BringToFront(ids[0])),
    ];
    for (row, label, expected) in clicks {
        let rects = &painted[row].1;
        let pos = rects
            .iter()
            .find(|(name, _)| *name == label)
            .unwrap_or_else(|| panic!("the {label} button is painted on row {row}"))
            .1
            .center();
        let press = |pressed| pointer_button(pos, pressed);
        frame(vec![egui::Event::PointerMoved(pos)]);
        frame(vec![press(true)]);
        let action = frame(vec![press(false)])[row].0.clone();
        assert_eq!(action, Some(expected.clone()), "{label} on row {row}");
        desk.object(expected);
    }
    let seen: Vec<_> = desk
        .marks()
        .items()
        .iter()
        .map(|m| (m.id, m.hidden, m.locked))
        .collect();
    assert_eq!(seen, [(ids[1], false, true), (ids[0], true, false)]);
}

/// No drawing tool may share a chord with an order.
///
/// The rail arms tools with `key_pressed`, which does not consume the
/// key, and it runs before the trading shortcuts — so a shared chord
/// fires *both*. `Shift+B` armed the sell mark and bought at market;
/// `Shift+F` armed a Fib extension and flattened the position. Neither
/// is a thing a trader can be asked to remember around.
#[test]
fn no_drawing_shortcut_shares_a_chord_with_an_order() {
    let orders = [
        ("buy at market", PAPER_BUY_SHORTCUT),
        ("sell at market", PAPER_SELL_SHORTCUT),
        ("reverse", PAPER_REVERSE_SHORTCUT),
        ("flatten", PAPER_FLATTEN_SHORTCUT),
        ("cancel working orders", PAPER_CANCEL_SHORTCUT),
    ];
    for tool in quantick_drawings::DRAWING_TOOLS {
        let Some(shortcut) = tool.shortcut() else {
            continue;
        };
        for (name, order) in orders {
            // The rail matches key *and* shift exactly, so `B` and
            // `Shift+B` are genuinely different chords — which is what
            // lets the marks keep the letter of the side they mean.
            let same_chord = Some(order.logical_key) == crate::drawings::shortcut_key(shortcut)
                && order.modifiers.shift == shortcut.shift
                && !order.modifiers.command
                && !order.modifiers.alt;
            assert!(
                !same_chord,
                "{} shares its chord with {name}: one keystroke would draw and trade",
                tool.id()
            );
        }
    }
}

#[test]
fn the_repeat_pin_keeps_the_drawing_tool_armed() {
    let (mut app, _commands) = bare_app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);

    // Pinned, the tool stays armed for the next object; unpinned it goes
    // back to the pointer (`every_toolbox_drawing_can_be_plotted_on_the_chart`).
    app.surfaces.toolrail.set_repeat(true);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 320.0));
    assert_eq!(
        app.surfaces
            .toolrail
            .tool()
            .drawing_tool()
            .map(|tool| tool.id()),
        Some("horizontal-line"),
        "the repeat pin keeps the tool armed"
    );
    assert_eq!(app.active_tab().flow_pane.drawings.items().len(), 1);
}

#[test]
fn escape_walks_confirm_draft_selection_then_pointer() {
    let mut h = canvas_harness();

    // Draft first: Esc cancels it and returns to Pointer.
    arm_drawing_from_toolbox(&mut h, "rectangle");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    assert_eq!(h.state().active_tab().flow_pane.drawings.draft_len(), 1);
    step_events(&mut h, vec![key_press(egui::Key::Escape)]);
    assert!(
        h.state().active_tab().flow_pane.drawings.draft().is_none(),
        "Esc cancels the draft"
    );
    assert_eq!(h.state().surfaces.toolrail.tool(), Tool::Pointer);

    // A locked selection with a pending confirmation: Esc peels one
    // layer per press — confirm, then selection, then nothing new.
    (h.state_mut().surfaces.toolrail).arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_at(&mut h, egui::pos2(700.0, 300.0));
    (h.state_mut().active_tab_mut().flow_pane.drawings).set_selected_locked(true);
    step_events(&mut h, vec![key_press(egui::Key::Delete)]);
    assert!(
        h.state().surfaces.drawing_chrome.delete_confirm(),
        "the confirmation is pending"
    );
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts
            .iter()
            .any(|text| text.contains("Delete locked drawing?")),
        "the confirmation appears next to the trigger; painted: {texts:?}"
    );
    assert_eq!(h.state().active_tab().flow_pane.drawings.items().len(), 1);

    step_events(&mut h, vec![key_press(egui::Key::Escape)]);
    assert!(
        !h.state().surfaces.drawing_chrome.delete_confirm(),
        "first Esc cancels the confirm"
    );
    assert!(
        (h.state().active_tab().flow_pane.drawings.selected()).is_some(),
        "the selection survives"
    );

    step_events(&mut h, vec![key_press(egui::Key::Escape)]);
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        None,
        "second Esc deselects"
    );
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.items().len(),
        1,
        "nothing was deleted"
    );
}

/// A press on bare canvas whose own frame ends on a line pressed no line.
#[test]
fn a_flick_onto_a_line_within_the_press_frame_does_not_select_it() {
    let (app, _commands) = app_with_history(200);
    let mut h = app_harness(app, TEST_WINDOW);
    let chart = h.state().active_tab().flow_pane.frame.chart_area;
    let on = chart.expect("the pane laid out").egui().center();
    place_drawing(&mut h, "horizontal-line", &[on]);
    h.state_mut().surfaces.toolrail.arm(Tool::Pointer);
    let from = on - egui::vec2(120.0, 60.0);
    let flick = [press_at(from, true), vec![egui::Event::PointerMoved(on)]].concat();
    for (press, selects) in [(press_at(on, true), true), (flick, false)] {
        h.state_mut()
            .active_tab_mut()
            .flow_pane
            .drawings
            .select(None);
        h.run_steps(2);
        step_with(&mut h, [press, press_at(on, false)]);
        let selected = h.state().active_tab().flow_pane.drawings.selected_id();
        assert_eq!(selected.is_some(), selects);
    }
}
