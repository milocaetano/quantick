use super::bare_canvas::app_with_history;
use super::*;

#[test]
fn text_properties_t_commits_and_rearms_without_copying_content() {
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    crate::theme::install_fonts(&h.ctx);
    arm_drawing_from_toolbox(&mut h, "text");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    step_events(&mut h, vec![egui::Event::Text("first note".into())]);
    let drawing = (h.state_mut().active_tab_mut().flow_pane.drawings)
        .selected_mut()
        .unwrap();
    let payload = drawing
        .payload
        .as_any_mut()
        .downcast_mut::<quantick_drawings::TextPayload>()
        .unwrap();
    payload.size_px = 28.0;
    payload.appearance.bold = true;
    payload.appearance.italic = true;
    h.step();
    let repeat = (h.state().surfaces.drawing_chrome.context_bar())
        .draw_again_rect()
        .expect("T is offered");
    step_events(&mut h, vec![egui::Event::PointerMoved(repeat.center())]);
    click_at(&mut h, repeat.center());
    h.step();
    assert_eq!(
        h.state().surfaces.toolrail.tool(),
        Tool::Drawing(drawing_tool("text"))
    );
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None
    );
    click_at(&mut h, egui::pos2(850.0, 420.0));
    h.step();
    let items = h.state().active_tab().flow_pane.drawings.items();
    assert_eq!(items.len(), 2);
    assert_ne!(items[0].id, items[1].id);
    assert_eq!(
        items[0].tool.inline_text(items[0].payload.as_ref()),
        Some("first note")
    );
    let second = items[1]
        .payload
        .as_any()
        .downcast_ref::<quantick_drawings::TextPayload>()
        .unwrap();
    assert!(second.text.is_empty());
    assert_eq!(second.size_px, 28.0);
    assert!(second.appearance.bold && second.appearance.italic);
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        Some(1)
    );
}

#[test]
fn inline_note_moves_out_of_the_chart_with_its_anchor_during_pan_and_zoom() {
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    arm_drawing_from_toolbox(&mut h, "text");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    step_events(&mut h, vec![egui::Event::Text("anchored".into())]);
    let anchor = h.state().active_tab().flow_pane.drawings.items()[0].points[0];
    let editor = |ctx: &egui::Context| {
        ctx.memory(|memory| memory.area_rect(egui::Id::unique("inline-text-editor")))
            .unwrap()
    };
    let first = editor(&h.ctx);
    let total = h.state().active_tab().flow_pane.slots();
    (h.state_mut().active_tab_mut().flow_pane.model.viewport).pan_pixels(-1200.0, total);
    h.step();
    let moved = editor(&h.ctx);
    let chart = (h.state().active_tab().flow_pane.frame.chart_area.unwrap()).egui();
    assert!(
        moved.left() < chart.left(),
        "the editor must not pin to the chart edge: {moved:?}"
    );
    assert!(moved.left() < first.left());
    (h.state_mut().active_tab_mut().flow_pane.model.viewport).zoom(1.4);
    h.step();
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.items()[0].points[0],
        anchor
    );
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        Some(0)
    );
}

/// A text note is placed *empty*, and its words are its content — so the
/// caret goes into the object, on the chart, on the frame it lands. It
/// used to open the settings panel instead, which put the field on the
/// far side of the screen from the note being written.
#[test]
fn placing_a_text_note_opens_the_editor_in_the_note_itself() {
    let mut h = canvas_harness();
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None
    );

    arm_drawing_from_toolbox(&mut h, "text");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    let index = (h.state().surfaces.drawing_chrome.inline_text_editing())
        .expect("the one tool that arrives empty takes the caret");
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.items()[index]
            .tool
            .id(),
        "text"
    );
    assert!(
        h.ctx.memory(|memory| memory.focused().is_some()),
        "the field opens focused: a caret nobody can see is a click nobody was told about"
    );
    assert!(
        !h.state().surfaces.drawing_chrome.inspector_open(),
        "the panel is no longer how a note is written"
    );

    // …and no other tool takes the caret: the keyboard stays with the
    // chart for everything whose content is geometry.
    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click_at(&mut h, egui::pos2(640.0, 320.0));
    h.step();
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None,
        "a line is complete when it is drawn; it gets the bar, not a caret"
    );
}

/// At the chart edge, the editor keeps the note's anchor and clips its paint
/// instead of flipping away from the words' committed position.
#[test]
fn the_field_stays_anchored_when_a_note_has_no_room_above_it() {
    let mut h = armed_harness("text");
    // As high in the chart as a note can be placed.
    let chart = (h.state().active_tab().flow_pane.frame.chart_area)
        .expect("a drawn chart")
        .egui();
    click_at(&mut h, egui::pos2(700.0, chart.top() + 2.0));
    let output = frame(&mut h);
    assert!(
        (h.state().surfaces.drawing_chrome.inline_text_editing()).is_some(),
        "the editor is open"
    );

    let editor = (h.ctx)
        .memory(|memory| memory.area_rect(egui::Id::unique("inline-text-editor")))
        .expect("the editor retains its chart position");
    assert!(
        editor.top() < chart.top(),
        "the editor must stay above its anchor: {editor:?} against {chart:?}"
    );
    for shape in &output.shapes {
        if let egui::Shape::Text(text) = &shape.shape
            && text.galley.text() == INLINE_TEXT_HINT
        {
            assert!(chart.contains_rect(shape.clip_rect));
        }
    }
}

/// Fixing a typo has to be possible. Placing a note no longer opens the
/// panel, so the way back into its words is the object itself: pointing
/// at a note and double clicking asks to type in it, the same reading as
/// double clicking a curve to open its settings.
#[test]
fn a_double_click_on_a_note_opens_its_editor_again() {
    let mut h = armed_harness("text");
    let position = egui::pos2(700.0, 300.0);
    click_at(&mut h, position);
    h.step();
    step_events(&mut h, vec![egui::Event::Text("swing high".to_owned())]);
    let app = h.state_mut();
    (app.surfaces.drawing_chrome)
        .edit()
        .commit_inline_text(&mut app.runtime.tabs);
    h.step();
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None,
        "the editor is closed"
    );

    // The placement click has to age out of egui's click sequence first:
    // it counts presses closer than `max_double_click_delay` as a double
    // and twice that as a triple, so without the quiet stretch the pair
    // below is reported as a *triple* click and `double_clicked()` never
    // fires. Derived from egui's own default, not a magic frame count.
    let quiet = h
        .ctx
        .options(|options| options.input_options.max_double_click_delay)
        * 2.0;
    let frames = (quiet / f64::from(h.ctx.input(|input| input.predicted_dt))).ceil() as usize + 2;
    for _ in 0..frames {
        h.step();
    }

    // Two clicks on the note the way a hand makes them.
    click_at(&mut h, position);
    click_at(&mut h, position);
    h.step();
    let index = (h.state().surfaces.drawing_chrome.inline_text_editing())
        .expect("a double click on the note reopens its editor");
    let drawing = &h.state().active_tab().flow_pane.drawings.items()[index];
    assert_eq!(
        drawing.tool.inline_text(drawing.payload.as_ref()),
        Some("swing high"),
        "and it opens on the words already there"
    );
}

/// The editor belongs to one note on one pane of one tab. Switching tabs
/// with it open closes it and records the edit where the note actually
/// lives — never against whatever object sits at that index on the tab
/// now in front.
#[test]
fn switching_tabs_closes_the_editor_and_leaves_the_note_on_its_own_tab() {
    let mut h = armed_harness("text");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    step_events(&mut h, vec![egui::Event::Text("mine".to_owned())]);
    assert!((h.state().surfaces.drawing_chrome.inline_text_editing()).is_some());
    let home = h.state().runtime.tabs.active_id();

    h.state_mut()
        .open_tab("binance".to_owned(), "TESTUSDT".to_owned(), None);
    h.step();
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None,
        "the editor does not follow the trader to another tab"
    );
    // The new tab starts on Default, a different workspace. The words stay
    // with the original scope even though both tabs show the same market.
    h.step();
    let mirrored = (h.state().runtime.tabs.iter_with_ids())
        .find(|(id, _)| *id != home)
        .map(|(_, tab)| tab)
        .expect("the new tab")
        .flow_pane
        .drawings
        .items();
    assert!(
        mirrored.is_empty(),
        "a different workspace has its own drawings"
    );

    let owner = h.state().runtime.tabs.by_id(home).expect("home tab");
    let drawing = &owner.flow_pane.drawings.items()[0];
    assert_eq!(
        drawing.tool.inline_text(drawing.payload.as_ref()),
        Some("mine"),
        "the words stayed with the note"
    );
    assert_eq!(
        owner.flow_pane.gestures.content_editing, None,
        "and the pane holding it stopped suppressing it, so it paints again"
    );
}

/// The `QUANTICK_TEXT_NOTE` hook reaches the editor without a hand: it
/// places a note and opens it through the very calls a click makes, so a
/// screenshot of this state is a screenshot of the real surface.
#[test]
fn the_text_note_hook_opens_the_editor_without_a_click() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .drawing_chrome
        .edit()
        .set_pending_text_note(true);
    run_frame(&mut app, &ctx);
    let index = app
        .surfaces
        .drawing_chrome
        .inline_text_editing()
        .expect("the hook opened the editor");
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[index].tool.id(),
        "text"
    );
}

/// What is typed lands in the object, and Escape closes the editor
/// without eating the words — nor the selection the context bar hangs
/// off, which is the row that styles the note that was just written.
#[test]
fn typing_into_the_on_chart_editor_fills_the_note_and_escape_keeps_it() {
    let mut h = armed_harness("text");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    let index =
        (h.state().surfaces.drawing_chrome.inline_text_editing()).expect("the editor is open");

    step_events(&mut h, vec![egui::Event::Text("daily high".to_owned())]);
    h.step();
    let note = |app: &QuantickApp| -> String {
        let drawing = &app.active_tab().flow_pane.drawings.items()[index];
        drawing
            .tool
            .inline_text(drawing.payload.as_ref())
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(note(h.state()), "daily high", "the words reach the object");

    step_events(
        &mut h,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    h.step();
    assert_eq!(
        h.state().surfaces.drawing_chrome.inline_text_editing(),
        None,
        "Escape closes the editor"
    );
    assert_eq!(note(h.state()), "daily high", "and keeps what was typed");
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(index),
        "the note stays selected, so its context bar is still there"
    );
}
