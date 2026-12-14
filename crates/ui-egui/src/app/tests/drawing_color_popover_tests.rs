// The colour popover on the drawing context bar, driven through the app:
// the additive swatches, the inline custom picker and the fill slider must
// change the object without the popover closing under the pointer.

use super::bare_canvas::app_with_history;
use super::*;
use crate::drawings::StyleColor32;

/// Settled frames: the book worker's publication is adopted before each, and
/// the clock stands still.
fn settle(h: &mut AppHarness) {
    pin_frame_clock(&h.ctx);
    settle_workers(h.state_mut());
    h.step();
    settle_workers(h.state_mut());
    h.step();
}

/// A selected rectangle with its colour popover open and laid out.
///
/// Settled frames, because the book worker publishes the backfill whenever
/// its thread is scheduled and that first publication moves the bar from
/// above the rectangle to below it: a slot read before it lands is where
/// the bar no longer is, and the click dismisses the bar instead.
fn rectangle_with_open_palette() -> AppHarness {
    let (app, _commands) = app_with_history(200);
    let mut h = pinned_harness(app, TEST_WINDOW);
    settle(&mut h);
    h.state_mut()
        .surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("rectangle")));
    click_at(&mut h, egui::pos2(500.0, 250.0));
    click_at(&mut h, egui::pos2(700.0, 350.0));
    settle(&mut h);
    let app = h.state();
    assert_eq!(app.active_tab().flow_pane.drawings.selected(), Some(0));
    let slot = (app.surfaces.drawing_chrome.context_bar().color_rect())
        .expect("the bar renders its colour slot");
    click_at(&mut h, slot.center());
    // A second frame lets the popover settle the size it opens with.
    h.step();
    assert!(
        h.state()
            .surfaces
            .drawing_chrome
            .context_bar()
            .popover_open()
    );
    h
}

fn rectangle_style(app: &QuantickApp) -> drawings::DrawingStyle {
    app.active_tab().flow_pane.drawings.items()[0].style
}

/// The rectangle's anchors, to prove a drag on the popover never reached it.
fn rectangle_points(app: &QuantickApp) -> String {
    format!(
        "{:?}",
        app.active_tab().flow_pane.drawings.items()[0].points
    )
}

#[test]
fn the_palette_offers_pure_red_green_blue_and_their_mixes() {
    let mut h = rectangle_with_open_palette();
    // The theme row holds eight; the additive row follows it.
    let bar = h.state().surfaces.drawing_chrome.context_bar();
    let red = bar.swatch_rect(8).expect("the additive row is rendered");
    let white = bar.swatch_rect(14).expect("white closes the additive row");
    assert!(bar.swatch_rect(15).is_none());
    click_at(&mut h, red.center());
    h.step();
    assert_eq!(
        rectangle_style(h.state()).color32(),
        egui::Color32::from_rgb(255, 0, 0)
    );
    click_at(&mut h, white.center());
    h.step();
    assert_eq!(rectangle_style(h.state()).color32(), egui::Color32::WHITE);
}

#[test]
fn dragging_the_fill_slider_changes_the_fill_and_keeps_the_popover() {
    let mut h = rectangle_with_open_palette();
    let before = rectangle_style(h.state()).fill_alpha;
    let points = rectangle_points(h.state());
    let slider = (h.state().surfaces.drawing_chrome.context_bar())
        .fill_slider_rect()
        .expect("a rectangle has an interior, so the fill row is shown");
    let start = egui::pos2(slider.left() + 4.0, slider.center().y);
    let end = egui::pos2(slider.right() - 4.0, slider.center().y);
    drag_on(&mut h, start, end);
    h.step();
    let app = h.state();
    assert_ne!(rectangle_style(app).fill_alpha, before, "the fill moved");
    assert!(
        app.surfaces.drawing_chrome.context_bar().popover_open(),
        "a drag on the slider is not a drag of the chart"
    );
    assert_eq!(app.active_tab().flow_pane.drawings.selected(), Some(0));
    assert_eq!(rectangle_points(app), points, "the rectangle did not move");
}

#[test]
fn the_custom_picker_opens_inline_and_recolours_without_closing() {
    let mut h = rectangle_with_open_palette();
    let app = h.state();
    let before = rectangle_style(app).color32();
    let undo_before = app.active_tab().flow_pane.drawings.undo_depth();
    let points = rectangle_points(app);
    let toggle = (app.surfaces.drawing_chrome.context_bar())
        .custom_toggle_rect()
        .expect("the custom row is rendered");
    click_at(&mut h, toggle.center());
    // The taller popover is re-measured and may flip above the bar.
    h.run_steps(2);
    let app = h.state();
    assert_eq!(
        app.active_tab().flow_pane.drawings.undo_depth(),
        undo_before,
        "opening the picker is not an edit"
    );
    let picker = (app.surfaces.drawing_chrome.context_bar())
        .custom_picker_rect()
        .expect("custom expands the picker inside the popover");
    // The saturation/value square fills the middle of egui's picker, under
    // its numeric row and preview and above the hue strip.
    let start = picker.center();
    let end = picker.center() + egui::vec2(-30.0, 15.0);
    drag_on(&mut h, start, end);
    h.step();
    let app = h.state();
    assert_ne!(rectangle_style(app).color32(), before, "the colour moved");
    assert_eq!(rectangle_points(app), points, "the rectangle did not move");
    let bar = app.surfaces.drawing_chrome.context_bar();
    assert!(bar.popover_open());
    assert!(
        bar.custom_picker_rect().is_some(),
        "the picker stays open under the pointer"
    );
    // A plain click inside the picker must not dismiss it either.
    click_at(&mut h, end);
    h.step();
    assert!(
        h.state()
            .surfaces
            .drawing_chrome
            .context_bar()
            .popover_open()
    );
}
