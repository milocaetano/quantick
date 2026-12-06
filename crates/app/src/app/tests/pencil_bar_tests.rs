// The armed pencil keeps the selected stroke's context bar: the trader
// restyles strokes between strokes. Every other armed tool still takes the bar
// off the canvas. These scenarios drive the real pointer path end to end.

use super::bare_canvas::app_with_history;
use super::*;
use crate::drawings::StyleColor32;
use crate::theme;

const STROKE_FROM: egui::Pos2 = egui::pos2(620.0, 300.0);
const STROKE_TO: egui::Pos2 = egui::pos2(760.0, 380.0);

fn brush() -> Tool {
    Tool::Drawing(drawing_tool("brush"))
}

/// An app with the pencil armed from the toolbox and one finished stroke.
fn pencil_with_one_stroke() -> (QuantickApp, egui::Context) {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    arm_drawing_from_toolbox(&mut app, &ctx, "brush");
    drag_chart(&mut app, &ctx, STROKE_FROM, STROKE_TO);
    run_frame(&mut app, &ctx);
    (app, ctx)
}

fn stroke_box() -> egui::Rect {
    egui::Rect::from_two_pos(STROKE_FROM, STROKE_TO)
}

fn item_count(app: &QuantickApp) -> usize {
    app.active_tab().flow_pane.drawings.items().len()
}

/// A hand reaches the bar before it presses it.
fn hover(app: &mut QuantickApp, ctx: &egui::Context, at: egui::Pos2) {
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(at)]);
}

/// Finishing a stroke selects it and shows its bar, clear of the stroke, with
/// the pencil still in the hand.
#[test]
fn a_finished_stroke_shows_its_bar_while_the_pencil_stays_armed() {
    let (app, _ctx) = pencil_with_one_stroke();
    assert_eq!(item_count(&app), 1, "one stroke was drawn");
    assert_eq!(
        app.active_tab().flow_pane.drawings.selected(),
        Some(0),
        "the finished stroke is selected"
    );
    assert_eq!(
        app.surfaces.toolrail.tool(),
        brush(),
        "the pencil stays armed"
    );
    let bar = app
        .surfaces
        .drawing_chrome
        .context_bar_rect()
        .expect("the armed pencil keeps the stroke's bar");
    assert!(
        !bar.intersects(stroke_box()),
        "the bar opens above or below the stroke, not over it"
    );
}

/// Recolouring from the bar keeps the pencil armed and the next stroke takes
/// the new colour.
#[test]
fn recolouring_from_the_bar_keeps_the_pencil_and_colours_the_next_stroke() {
    let (mut app, ctx) = pencil_with_one_stroke();
    let slot = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .color_rect()
        .expect("the stroke's bar renders its colour slot");
    hover(&mut app, &ctx, slot.center());
    click_chart(&mut app, &ctx, slot.center());
    run_frame(&mut app, &ctx);
    let buy = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .swatch_rect(3)
        .expect("the palette opened under the slot");
    click_chart(&mut app, &ctx, buy.center());
    run_frame(&mut app, &ctx);
    let recoloured = app.active_tab().flow_pane.drawings.items()[0].style;
    assert_eq!(
        recoloured.color32(),
        theme::BUY,
        "the stroke took the swatch"
    );
    assert_eq!(
        app.surfaces.toolrail.tool(),
        brush(),
        "restyling from the bar keeps the pencil armed"
    );

    drag_chart(
        &mut app,
        &ctx,
        egui::pos2(640.0, 420.0),
        egui::pos2(780.0, 460.0),
    );
    let items = app.active_tab().flow_pane.drawings.items();
    assert_eq!(items.len(), 2, "the next stroke was drawn");
    assert_eq!(
        items[1].style, recoloured,
        "the next stroke opens with the last look"
    );
}

/// A press on the bar is the bar's: a click opens its slot, and a drag begun
/// on it draws nothing, even where it ends on the chart.
#[test]
fn a_press_on_the_bar_does_not_start_a_stroke() {
    let (mut app, ctx) = pencil_with_one_stroke();
    let slot = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .color_rect()
        .expect("the stroke's bar renders its colour slot");
    hover(&mut app, &ctx, slot.center());
    click_chart(&mut app, &ctx, slot.center());
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces
            .drawing_chrome
            .context_bar()
            .swatch_rect(0)
            .is_some(),
        "the click reached the bar and opened its palette"
    );
    drag_chart(&mut app, &ctx, slot.center(), egui::pos2(700.0, 460.0));
    run_frame(&mut app, &ctx);
    assert_eq!(item_count(&app), 1, "a press begun on the bar drew nothing");
    assert_eq!(
        app.surfaces.toolrail.tool(),
        brush(),
        "pressing the bar leaves the pencil armed"
    );
}

/// A press-drag off the bar starts a new stroke, which gets its own bar.
#[test]
fn a_second_stroke_gets_its_own_selection_and_bar() {
    let (mut app, ctx) = pencil_with_one_stroke();
    let second_from = egui::pos2(640.0, 420.0);
    let second_to = egui::pos2(780.0, 460.0);
    // The rect is only recorded when a bar draws: forget the first one.
    app.surfaces.drawing_chrome.forget_context_bar_rect();
    drag_chart(&mut app, &ctx, second_from, second_to);
    run_frame(&mut app, &ctx);
    assert_eq!(item_count(&app), 2, "the drag off the bar drew a stroke");
    assert_eq!(
        app.active_tab().flow_pane.drawings.selected(),
        Some(1),
        "the new stroke is the selection"
    );
    assert_eq!(app.surfaces.toolrail.tool(), brush(), "still armed");
    let bar = app
        .surfaces
        .drawing_chrome
        .context_bar_rect()
        .expect("the new stroke has its own bar");
    assert!(
        bar.max.y <= second_from.y,
        "the new bar opens above the new stroke"
    );
}

/// Any armed tool other than the pencil still takes the bar off the canvas.
#[test]
fn an_armed_line_tool_still_hides_the_bar() {
    let (mut app, ctx) = pencil_with_one_stroke();
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "the armed pencil has the bar"
    );
    app.surfaces.drawing_chrome.forget_context_bar_rect();
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_none(),
        "an armed horizontal line hides the stroke's bar"
    );
}

/// Hover then click the stroke bar's pencil button.
fn click_bar_pencil(app: &mut QuantickApp, ctx: &egui::Context) {
    let pencil = app
        .surfaces
        .drawing_chrome
        .context_bar()
        .draw_again_rect()
        .expect("the stroke's bar offers its pencil");
    hover(app, ctx, pencil.center());
    click_chart(app, ctx, pencil.center());
    run_frame(app, ctx);
}

/// The OS cursor of a frame with the pointer resting at `at`.
fn cursor_at(app: &mut QuantickApp, ctx: &egui::Context, at: egui::Pos2) -> egui::CursorIcon {
    hover(app, ctx, at);
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(at)])
        .platform_output
        .cursor_icon
}

/// The stroke's bar offers its pencil while that pencil is armed, and a click
/// on it puts the pencil down right there: the stroke stays selected and a
/// later drag on the chart draws nothing.
#[test]
fn the_bars_pencil_puts_the_armed_pencil_down() {
    let (mut app, ctx) = pencil_with_one_stroke();
    click_bar_pencil(&mut app, &ctx);
    assert_eq!(app.surfaces.toolrail.tool(), Tool::Pointer, "put down");
    assert_eq!(app.active_tab().flow_pane.drawings.selected(), Some(0));
    let (from, to) = (egui::pos2(500.0, 420.0), egui::pos2(560.0, 460.0));
    drag_chart(&mut app, &ctx, from, to);
    run_frame(&mut app, &ctx);
    assert_eq!(item_count(&app), 1, "the put-down pencil draws nothing");
}

/// The trader picks the pencil up again from the bar and draws a second stroke.
#[test]
fn the_unlit_bar_pencil_arms_the_pencil_again() {
    let (mut app, ctx) = pencil_with_one_stroke();
    click_bar_pencil(&mut app, &ctx);
    assert_eq!(app.surfaces.toolrail.tool(), Tool::Pointer, "put down");
    click_bar_pencil(&mut app, &ctx);
    assert_eq!(app.surfaces.toolrail.tool(), brush(), "armed again");
    let (from, to) = (egui::pos2(640.0, 420.0), egui::pos2(780.0, 460.0));
    drag_chart(&mut app, &ctx, from, to);
    run_frame(&mut app, &ctx);
    assert_eq!(item_count(&app), 2, "the re-armed pencil draws a stroke");
}

/// The trader presses Esc twice with a stroke selected: the pencil is down.
#[test]
fn esc_twice_puts_the_pencil_down() {
    let (mut app, ctx) = pencil_with_one_stroke();
    for _ in 0..2 {
        run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
        run_frame(&mut app, &ctx);
    }
    assert_eq!(app.surfaces.toolrail.tool(), Tool::Pointer);
    assert_eq!(item_count(&app), 1, "Esc keeps the finished stroke");
}

/// The trader hovers an empty chart area: the pencil hides the OS cursor,
/// any other armed tool keeps the crosshair.
#[test]
fn the_armed_pencil_hides_the_os_cursor_and_other_tools_keep_the_crosshair() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let empty = STROKE_FROM;
    app.surfaces.toolrail.arm(brush());
    let pencil = cursor_at(&mut app, &ctx, empty);
    assert_eq!(
        pencil,
        egui::CursorIcon::None,
        "the pencil glyph replaces it"
    );
    let line = Tool::Drawing(drawing_tool("trend-line"));
    app.surfaces.toolrail.arm(line);
    let line = cursor_at(&mut app, &ctx, empty);
    assert_eq!(
        line,
        egui::CursorIcon::Crosshair,
        "a line keeps the crosshair"
    );
}

/// A selected rectangle, whose bar the armed pencil clears, hands the bar to
/// the pencil's own, which is narrower.
#[test]
fn a_selected_rectangle_hands_its_bar_to_the_armed_pencils() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("rectangle")));
    click_chart(&mut app, &ctx, egui::pos2(500.0, 250.0));
    click_chart(&mut app, &ctx, egui::pos2(700.0, 350.0));
    run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().flow_pane.drawings.selected(), Some(0));
    let rectangle = app.surfaces.drawing_chrome.context_bar_rect();
    let rectangle = rectangle.expect("the finished rectangle has its bar");

    app.surfaces.drawing_chrome.forget_context_bar_rect();
    app.surfaces.toolrail.arm(brush());
    run_frame(&mut app, &ctx);
    let pencil = app.surfaces.drawing_chrome.context_bar_rect();
    let pencil = pencil.expect("the armed pencil shows its own bar");
    assert!(
        pencil.width() < rectangle.width(),
        "{pencil:?} / {rectangle:?}"
    );
}

/// Arming the pencil opens its own bar with nothing selected; a click on the
/// chart hides it, and a right-click brings it back clear of the cursor,
/// without the chart's menu.
#[test]
fn the_armed_pencil_opens_its_bar_and_a_right_click_brings_it_back() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    arm_drawing_from_toolbox(&mut app, &ctx, "brush");
    run_frame(&mut app, &ctx);
    let chrome = |app: &QuantickApp| app.surfaces.drawing_chrome.context_bar_rect();
    assert!(chrome(&app).is_some(), "arming the pencil opens its bar");
    app.surfaces.drawing_chrome.forget_context_bar_rect();
    click_chart(&mut app, &ctx, STROKE_FROM);
    run_frame(&mut app, &ctx);
    assert!(chrome(&app).is_none(), "a chart click hides it");
    let open = right_click(&mut app, &ctx, STROKE_FROM);
    assert!(
        painted_text_center(&open, "Anchor VWAP here").is_none(),
        "the armed pencil's right-click opens no menu"
    );
    let bar = chrome(&app).expect("the right-click brought the bar back");
    assert!(!bar.contains(STROKE_FROM), "clear of the cursor: {bar:?}");
    assert_eq!(item_count(&app), 0, "nothing was drawn");
}

/// A right-click: pointer there, secondary press and release.
fn right_click(app: &mut QuantickApp, ctx: &egui::Context, at: egui::Pos2) -> egui::FullOutput {
    for pressed in [true, false] {
        run_frame_with_events(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(at),
                super::drawings_tests::secondary_button(at, pressed),
            ],
        );
    }
    run_frame(app, ctx)
}

/// Texts painted on the price axis of the flow pane within a pixel of `y`.
fn axis_texts_at(app: &QuantickApp, output: &egui::FullOutput, y: f32) -> Vec<String> {
    let axis = app
        .active_tab()
        .flow_pane
        .frame
        .chart_rect
        .expect("laid out")
        .right();
    (painted_texts_at(output).into_iter())
        .filter(|(_, at)| at.x > axis && (at.y - y).abs() < 1.0)
        .map(|(text, _)| text)
        .collect()
}

/// The armed pencil writes the pointer's price on the right axis with the
/// pointer-price layer off; the pointer tool, with it off, does not.
#[test]
fn the_armed_pencil_writes_the_pointer_price_with_its_layer_off() {
    for (row, tool, written) in [("pencil", brush(), true), ("pointer", Tool::Pointer, false)] {
        let (mut app, _commands) = app_with_history(200);
        let ctx = egui::Context::default();
        run_frame(&mut app, &ctx);
        let layer = quantick_layers::ChartLayer::PointerPrice;
        let mut actions = quantick_layers::LayerActions::default();
        (app.active_tab_mut().flow_pane).set_layer_visible(layer, false, &mut actions);
        app.surfaces.toolrail.arm(tool);
        hover(&mut app, &ctx, STROKE_FROM);
        let output = run_frame(&mut app, &ctx);
        let texts = axis_texts_at(&app, &output, STROKE_FROM.y);
        assert_eq!(!texts.is_empty(), written, "{row}: {texts:?}");
    }
}

/// With the pencil armed on the flow chart, a right-click on the context
/// chart opens the pencil's bar there.
#[test]
fn the_armed_pencils_right_click_opens_its_bar_on_the_chart_it_lands_on() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = split_app(&ctx, 200);
    app.active_tab_mut().focus = PaneSide::Flow;
    app.surfaces.toolrail.arm(brush());
    run_frame(&mut app, &ctx);
    let other = app.active_tab().pane(PaneSide::Time(0)).frame.chart_area;
    let other = other.expect("the context chart laid out");
    right_click(&mut app, &ctx, other.center());
    let bar = app.surfaces.drawing_chrome.context_bar_rect();
    let bar = bar.expect("the right-click opened the pencil's bar");
    assert!(other.contains_rect(bar), "{bar:?} on {other:?}");
}

/// A layer menu open when the pencil is armed closes, and the chart reads
/// the pointer again.
#[test]
fn arming_the_pencil_closes_an_open_layer_menu() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let open = right_click(&mut app, &ctx, STROKE_FROM);
    assert!(
        painted_text_center(&open, "Anchor VWAP here").is_some(),
        "the menu opened"
    );
    app.surfaces.toolrail.arm(brush());
    run_frame(&mut app, &ctx);
    hover(&mut app, &ctx, STROKE_TO);
    let closed = run_frame(&mut app, &ctx);
    assert!(
        painted_text_center(&closed, "Anchor VWAP here").is_none(),
        "the armed pencil closed it"
    );
    assert_eq!(app.active_tab().flow_pane.hover_pos, Some(STROKE_TO));
}

/// The armed pencil's press draws, so hovering a paper order's line under it
/// lights none of the order's drag handles; the pointer tool's hover does.
#[test]
fn the_armed_pencil_hovering_a_paper_order_lights_no_drag_handle() {
    for (row, tool, lit) in [("pointer", Tool::Pointer, true), ("pencil", brush(), false)] {
        let ctx = egui::Context::default();
        let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
        let trades = [2, 6, 10, 14, 18].map(trade).to_vec();
        evt_tx.try_send(FeedEvent::Backfilled(trades)).unwrap();
        let tab_id = app.runtime.tabs.active_id();
        app.active_tab_mut().drain_feed_with_clock(tab_id, || 0);
        let price = Decimal::new(1005, 1);
        let paper = &mut app.active_tab_mut().paper;
        paper.apply_sim_command_for_tests(quantick_trading::Command::PlaceLimit {
            side: quantick_engine::Side::Buy,
            quantity: Decimal::ONE,
            price,
            bracket: quantick_trading::Bracket::none(),
            cancel_at: None,
            flat_only: false,
        });
        run_frame(&mut app, &ctx);
        app.surfaces.toolrail.arm(tool);
        let chart = app.active_tab().flow_pane.frame.chart_area;
        let chart = chart.expect("the pane laid out");
        let y = price_y(&app, PaneSide::Flow, 100.5);
        hover(&mut app, &ctx, egui::pos2(chart.center().x, y));
        let output = run_frame(&mut app, &ctx);
        let handles = painted_text(&output).contains(&"TP".to_owned());
        assert_eq!(handles, lit, "{row}");
    }
}
