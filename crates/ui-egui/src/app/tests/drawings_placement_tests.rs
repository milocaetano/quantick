use super::bare_canvas::app_with_history;
use super::*;
use crate::drawings::StyleColor32;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use crate::theme;
use quantick_appearance::Ground;

/// A right-click that lands on a drawing owns a section of the menu:
/// the object by name, rename, lock, hide, delete — and the lock keeps
/// guarding the delete there like everywhere else.
#[test]
fn the_drawing_section_of_the_menu_acts_on_the_clicked_object() {
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 700.0));
    let (mut app, _events, _commands, _book) = test_app();

    let rectangle = drawing_tool("rectangle");
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        pane.drawings
            .place(rectangle, quantick_drawings::ChartPoint::at(1.0, 100.0));
        pane.drawings
            .place(rectangle, quantick_drawings::ChartPoint::at(5.0, 110.0));
        let id = pane.drawings.items()[0].id;
        // The press half of the gesture, staged: the click resolved the
        // object and seeded the rename buffer, like the canvas path does.
        pane.model.menu.drawing = Some(id);
    }

    let menu_frame = |app: &mut QuantickApp, events: Vec<egui::Event>| {
        with_flow_pane(app, |pane, chrome| {
            let _ = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .show_in_root(ctx, |ui| pane.draw_layer_menu(ui, chrome));
                },
            );
        });
    };

    // Which verbs the section offers, and the locked delete's refusal, are
    // `quantick_chart_interaction::pane_menu`'s
    // (`locked_drawing_and_objects_keep_verbs_stable_ids_and_chip_order`);
    // this proves a click on the painted entry reaches the object.
    let click = |rects: &[(&'static str, egui::Rect)], label: &str| {
        let pos = rects
            .iter()
            .find(|(entry, _)| *entry == label)
            .unwrap_or_else(|| panic!("{label} is offered"))
            .1
            .center();
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            },
        ]
    };

    // Locked first: the delete is offered disabled and must do nothing.
    app.active_tab_mut()
        .flow_pane
        .drawings
        .set_locked_at(0, true);
    menu_frame(&mut app, Vec::new());
    let rects: Vec<_> = (app.active_tab().flow_pane.context_menu.menu_rects.iter())
        .map(|&(label, rect)| (label, rect.egui()))
        .collect();
    let events = click(&rects, "Delete");
    menu_frame(&mut app, events);
    assert_eq!(
        app.active_tab().flow_pane.drawings.items().len(),
        1,
        "a locked object never deletes from the menu"
    );

    app.active_tab_mut()
        .flow_pane
        .drawings
        .set_locked_at(0, false);
    menu_frame(&mut app, Vec::new());
    let rects: Vec<_> = (app.active_tab().flow_pane.context_menu.menu_rects.iter())
        .map(|&(label, rect)| (label, rect.egui()))
        .collect();
    let events = click(&rects, "Delete");
    menu_frame(&mut app, events);
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "unlocked, the menu's delete removes the object"
    );
    assert_eq!(
        app.active_tab().flow_pane.model.menu.drawing,
        None,
        "the section lets go of the object it deleted"
    );
}

/// The pane's half of the cmd aim's yield rule, end to end, and where
/// it draws the line: a held buy modifier over a drawing's **handle**
/// places nothing — the press goes to the drawing, so Shift still
/// levels a corner — while over its **body** and over bare canvas it
/// rests the order.
///
/// The body half is not a detail. A fixed-range profile's hit test
/// claims its whole histogram strip, so yielding bodies left a chart
/// with a profile on it with a region where the aim never appeared at
/// all. The paper-side tests hand `canvas_claimed` in by hand and so
/// prove only what the module does with the answer; this proves what
/// the pane puts in it.
#[test]
fn the_aim_yields_a_drawings_handle_but_not_its_body() {
    let mut h = armed_harness("trend-line");
    let start = egui::pos2(600.0, 400.0);
    let end = egui::pos2(800.0, 400.0);
    click_at(&mut h, start);
    click_at(&mut h, end);
    h.step();
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.items().len(),
        1,
        "the line is on the canvas"
    );
    assert!(
        h.state().active_tab().paper.working_orders().is_empty(),
        "placing it rested nothing"
    );

    // The line's own endpoint handle: Shift there means "level this",
    // and it is the only way to ask for that.
    click_with(&mut h, end, egui::Modifiers::SHIFT);
    h.step();
    assert!(
        h.state().active_tab().paper.working_orders().is_empty(),
        "a held modifier over a handle rests no order"
    );

    // Its body, midway between the anchors: a region, not a target.
    // Moving a body needs no modifier, so the aim wins here — this is
    // the pixel a volume profile's histogram strip used to swallow.
    click_with(&mut h, egui::pos2(700.0, 400.0), egui::Modifiers::SHIFT);
    h.step();
    assert_eq!(
        h.state().active_tab().paper.working_orders().len(),
        1,
        "over a body the aim still places"
    );

    // Bare canvas well clear of it: the aim is the last claimant, and
    // there is nothing left to claim.
    click_with(&mut h, egui::pos2(700.0, 200.0), egui::Modifiers::SHIFT);
    h.step();
    assert_eq!(
        h.state().active_tab().paper.working_orders().len(),
        2,
        "and on empty canvas the click is the order"
    );
}

/// Shift on a **corner of a finished channel**, driven through the real
/// app rather than through the tool alone.
///
/// The tool-level test proves the geometry; this proves the wiring, and
/// the two are not the same claim. The host reads the modifier in a
/// different place for editing than for placing, and a `Constrain::Free`
/// left behind in that second place would pass every unit test while the
/// feature was dead in the trader's hands — which is exactly the shape of
/// the preview-versus-commit split this PR started from.
#[test]
fn shift_on_a_corner_levels_a_channel_through_the_app() {
    let mut h = armed_harness("parallel-channel");

    let corner = egui::pos2(800.0, 340.0);
    click_at(&mut h, egui::pos2(600.0, 400.0));
    click_at(&mut h, corner);
    click_at(&mut h, egui::pos2(800.0, 460.0));
    h.step();

    let before = (h.state().active_tab().flow_pane.drawings.items().last())
        .expect("the channel was placed")
        .clone();
    assert!(
        (before.points[0].price - before.points[1].price).abs() > 1e-6,
        "it starts sloped, or there is nothing to straighten: {:?}",
        before.points
    );

    // Grab that same corner and carry it somewhere plainly not level.
    drag_with(
        &mut h,
        corner,
        egui::pos2(860.0, 290.0),
        egui::Modifiers::SHIFT,
    );

    let after = (h.state().active_tab().flow_pane.drawings.items().last())
        .expect("the channel is still there")
        .clone();
    assert!(
        (after.points[0].price - after.points[1].price).abs() < 1e-9,
        "the corner drag straightened it: {:?}",
        after.points
    );
}

/// Holding Shift while dragging a trend line lays it dead level: the host
/// reads the modifier on the drag that places it. A two-anchor tool
/// finishes on the release, so this also proves the constraint survives
/// the path where placement and completion are the same event.
#[test]
fn holding_shift_lays_a_trend_line_dead_level() {
    let mut h = armed_harness("trend-line");
    drag_with(
        &mut h,
        egui::pos2(600.0, 400.0),
        egui::pos2(800.0, 340.0),
        egui::Modifiers::SHIFT,
    );
    let line = (h.state().active_tab().flow_pane.drawings.items().last())
        .expect("the release finished the trend line")
        .clone();
    assert_eq!(line.tool.id(), "trend-line");
    assert_eq!(line.points.len(), 2);
    assert!(
        (line.points[0].price - line.points[1].price).abs() < 1e-9,
        "both ends sit on one price: {:?}",
        line.points
    );
    assert!(
        line.points[1].bar > line.points[0].bar,
        "and it still ran along the tape: {:?}",
        line.points
    );
}

/// What is under the cursor while the width is being set has to be a
/// *channel*. The complaint that opened this work was that it was a
/// straight line — and it was: the preview completed the geometry with
/// the pointer, the pointer was still on the trend line the drag drew,
/// and a corridor of no width is a line. Two rails means a corridor;
/// one stroke means the tool still looks broken.
#[test]
fn a_channel_being_shaped_previews_as_a_corridor() {
    let mut h = armed_harness("parallel-channel");
    let release = egui::pos2(800.0, 340.0);
    drag_on(&mut h, egui::pos2(600.0, 400.0), release);
    // The pointer has not moved since the release: the worst case, and
    // the frame the trader is actually looking at.
    let output = frame_with(&mut h, vec![egui::Event::PointerMoved(release)]);
    assert_eq!(h.state().active_tab().flow_pane.drawings.draft_len(), 2);
    let strokes = drawing_strokes(&output);
    assert!(
        strokes >= 2,
        "both rails have to be on screen, painted {strokes} stroke(s)"
    );
    // A draft that stopped following the pointer reads as frozen: it says
    // beside the cursor what the next click will do, wherever the hand goes.
    let hover = egui::pos2(820.0, 300.0);
    for output in [
        output,
        frame_with(&mut h, vec![egui::Event::PointerMoved(hover)]),
    ] {
        let texts = painted_text(&output);
        assert!(
            texts
                .iter()
                .any(|text| text.contains("Move to set the width")),
            "the draft must say what it is waiting for; painted: {texts:?}"
        );
    }
}

/// A click on the order-flow pane opens with that pane's ground: under the
/// light theme it is dark, so the light chart's saved look stays off it.
#[test]
fn a_click_on_the_flow_pane_opens_with_the_dark_ground_s_default() {
    let (mut app, _commands) = app_with_history(200);
    let presets = crate::scratch::ScratchFile::new("ground-default", "presets.toml");
    app.drawings.presets =
        quantick_drawings::presets::PresetStore::load_from(presets.path().to_path_buf());
    app.runtime
        .appearance
        .apply_candidate(quantick_appearance::LIGHT, false)
        .unwrap();
    let mut h = app_harness(app, TEST_WINDOW);
    let style = |rgb: [u8; 3]| quantick_drawings::DrawingStyle {
        color: quantick_appearance::PremultipliedRgba::from_rgb(rgb[0], rgb[1], rgb[2]),
        width_px: 2.0,
        fill_alpha: 0,
    };
    let (light, dark) = (style([220, 30, 30]), style([30, 90, 220]));
    let presets = &mut h.state_mut().drawings.presets;
    presets.set_default_style("horizontal-line", Ground::Light, Some(light));
    presets.set_default_style("horizontal-line", Ground::Dark, Some(dark));

    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();

    let items = h.state().active_tab().flow_pane.drawings.items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].style, dark);
}

/// Wiring only (the repaint rule is `quantick_drawings::look`'s): each frame
/// hands every pane's drawings the canvas its plot paints, so a theme switch
/// reaches a mark already on the chart.
#[test]
fn a_theme_switch_reaches_the_marks_through_the_painted_canvas() {
    let (mut app, _commands) = app_with_history(200);
    let presets = crate::scratch::ScratchFile::new("ground-follow", "presets.toml");
    app.drawings.presets =
        quantick_drawings::presets::PresetStore::load_from(presets.path().to_path_buf());
    app.runtime
        .appearance
        .apply_candidate(quantick_appearance::LIGHT, false)
        .unwrap();
    let mut h = app_harness(app, TEST_WINDOW);
    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click_at(&mut h, egui::pos2(700.0, 300.0));
    h.step();
    let light = h.state().active_tab().flow_pane.drawings.items()[0].style;

    (h.state_mut().runtime.appearance)
        .apply_candidate(quantick_appearance::DARK, false)
        .unwrap();
    h.step();
    let pane = &h.state().active_tab().flow_pane;
    let theme = h.state().runtime.appearance.resolved();
    let painted = pane
        .presentation
        .candles
        .canvas(&h.state().runtime.style, theme, pane.surface());
    assert_eq!(pane.drawings.canvas(), painted);
    let tool = pane.drawings.items()[0].tool;
    let dark = quantick_drawings::PresetContext::new(&h.state().drawings.presets, painted)
        .new_drawing(tool)
        .style;
    assert_eq!(pane.drawings.items()[0].style, dark);
    assert_ne!(dark, light, "the two themes ink a line differently");
}

/// Full UI interaction proof: every registered drawing is placed through
/// egui pointer events against the real chart frame. This catches the
/// original regression where multi-point tools silently ignored drags.
#[test]
fn every_toolbox_drawing_can_be_plotted_on_the_chart() {
    let mut h = canvas_harness();

    // Registry-driven, not a hand-written list: a tool added to
    // `DRAWING_TOOLS` without a rail path (family flyout, shortcut,
    // placement) fails here on the day it is registered, instead of
    // shipping unreachable.
    for (index, tool) in quantick_drawings::DRAWING_TOOLS.into_iter().enumerate() {
        arm_drawing_from_toolbox(&mut h, tool.id());
        let offset = index as f32;
        let origin = egui::pos2(560.0 + (offset % 4.0) * 50.0, 250.0 + (offset % 3.0) * 70.0);
        if tool.freehand() {
            // Held drag, not clicks — the gesture this tool declares.
            drag_on(&mut h, origin, origin + egui::vec2(60.0, 40.0));
            continue;
        }
        for anchor in 0..tool.required_points() {
            let step = anchor as f32;
            click_at(&mut h, origin + egui::vec2(step * 70.0, step * 50.0));
        }
    }

    let tools: Vec<_> = (h.state().active_tab().flow_pane.drawings.items().iter())
        .map(|drawing| drawing.tool)
        .collect();
    assert_eq!(tools, quantick_drawings::DRAWING_TOOLS);
    assert!(
        (h.state_mut().active_tab_mut().flow_pane.drawings.items())
            .iter()
            .all(|drawing| if drawing.tool.freehand() {
                drawing.points.len() >= 2
            } else {
                drawing.points.len() == drawing.tool.required_points()
            })
    );
    assert_eq!(
        h.state().surfaces.toolrail.tool(),
        Tool::Pointer,
        "placing a complete drawing restores navigation"
    );
}

/// The armed pencil keeps the finished stroke's bar, clear of the stroke:
/// the trader recolours it without putting the pencil down, and the next
/// stroke is already that colour.
#[test]
fn a_recoloured_stroke_sets_the_next_pencil_stroke() {
    let (mut app, _commands) = app_with_history(200);
    let presets = crate::scratch::ScratchFile::new("pencil-last-style", "presets.toml");
    app.drawings.presets =
        quantick_drawings::presets::PresetStore::load_from(presets.path().to_path_buf());
    let mut h = app_harness(app, TEST_WINDOW);
    arm_drawing_from_toolbox(&mut h, "brush");
    drag_on(&mut h, egui::pos2(620.0, 300.0), egui::pos2(760.0, 380.0));
    h.step();
    let bar = (h.state().surfaces.drawing_chrome.context_bar_rect())
        .expect("the armed pencil keeps the stroke's bar");
    let stroke = egui::Rect::from_two_pos(egui::pos2(620.0, 300.0), egui::pos2(760.0, 380.0));
    assert!(!bar.intersects(stroke), "the bar opens clear of the stroke");

    let slot = (h.state().surfaces.drawing_chrome.context_bar().color_rect())
        .expect("the stroke's bar renders its colour slot");
    // A hand reaches the bar before it presses it.
    step_events(&mut h, vec![egui::Event::PointerMoved(slot.center())]);
    click_at(&mut h, slot.center());
    h.step();
    let buy = (h.state().surfaces.drawing_chrome.context_bar())
        .swatch_rect(3)
        .expect("the palette opened under the slot");
    click_at(&mut h, buy.center());
    h.step();
    let recoloured = h.state().active_tab().flow_pane.drawings.items()[0].style;
    assert_eq!(recoloured.color32(), theme::BUY);
    assert_eq!(
        h.state().surfaces.toolrail.tool(),
        Tool::Drawing(drawing_tool("brush")),
        "restyling from the bar keeps the pencil in the hand"
    );

    // A press off the bar starts the next stroke.
    drag_on(&mut h, egui::pos2(640.0, 420.0), egui::pos2(780.0, 460.0));
    let items = h.state().active_tab().flow_pane.drawings.items();
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[1].style, recoloured,
        "the next stroke opens with the last look"
    );
    // Remembered on disk too, so a restart keeps it.
    let reloaded = quantick_drawings::presets::PresetStore::load_from(presets.path().to_path_buf());
    assert_eq!(
        quantick_drawings::PresetHost::default_style(&reloaded, "brush", Ground::Dark),
        Some(recoloured)
    );
}

#[test]
fn a_placed_fib_paints_its_levels_and_labels() {
    let mut h = armed_harness("fib-retracement");
    drag_on(&mut h, egui::pos2(600.0, 250.0), egui::pos2(900.0, 400.0));

    let texts = painted_text(&frame(&mut h));
    for label in ["61.8%", "38.2%", "50.0%"] {
        assert!(
            texts.iter().any(|text| text.contains(label)),
            "the standard retracement labels paint on the chart; painted: {texts:?}"
        );
    }
}
