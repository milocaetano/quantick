use super::*;
use crate::panel_test_support::TestPass as _;

/// One pass of a menu button holding a checkbox; returns the button's rect
/// and the checkbox's, when the menu is open.
fn pass(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    on: &mut bool,
) -> (egui::Rect, Option<egui::Rect>) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 300.0),
        )),
        events,
        ..Default::default()
    };
    let mut rects = (egui::Rect::NOTHING, None);
    let _ = ctx.test_pass(input, |ctx| {
        ctx.root_ui(|ui| {
            // Off the screen's edge, which would push the menu right.
            ui.horizontal(|ui| {
                ui.add_space(40.0);
                let shown = button(ui, egui::Button::new("Symbols"), |ui| {
                    ui.checkbox(on, "BTCUSDT").rect
                });
                rects = (shown.response.rect, shown.inner);
            });
        });
    });
    rects
}

fn click(at: egui::Pos2) -> Vec<Vec<egui::Event>> {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![
        vec![egui::Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ]
}

/// The 0.29 contract a menu of toggles relies on: ticking a box inside keeps
/// the menu open; a press outside closes it.
#[test]
fn a_click_inside_keeps_the_menu_open_and_one_outside_closes_it() {
    let ctx = egui::Context::default();
    let mut on = false;
    let (symbols, menu) = pass(&ctx, vec![], &mut on);
    assert!(menu.is_none(), "the menu starts closed");
    let mut checkbox = None;
    for events in click(symbols.center()) {
        checkbox = pass(&ctx, events, &mut on).1;
    }
    let checkbox = checkbox.expect("a click on the button opens the menu");
    for events in click(checkbox.center()) {
        let (_, shown) = pass(&ctx, events, &mut on);
        assert!(shown.is_some(), "a tick inside must not close the menu");
    }
    assert!(on, "the tick landed");
    let mut shown = Some(checkbox);
    for events in click(egui::pos2(390.0, 290.0)) {
        shown = pass(&ctx, events, &mut on).1;
    }
    assert!(shown.is_none(), "a press outside closes the menu");
}

/// 0.29's placement: `menu_spacing` below the button, the first item's text
/// under the button's.
#[test]
fn the_menu_opens_below_the_button_with_its_items_aligned_to_it() {
    let ctx = egui::Context::default();
    let mut on = false;
    let (symbols, _) = pass(&ctx, vec![], &mut on);
    for events in click(symbols.center()) {
        pass(&ctx, events, &mut on);
    }
    let style = ctx.global_style();
    let frame = egui::Frame::menu(&style);
    let (_, checkbox) = pass(&ctx, vec![], &mut on);
    let checkbox = checkbox.expect("the menu stays open");
    assert_eq!(checkbox.left(), symbols.left());
    assert_eq!(
        checkbox.top(),
        symbols.bottom() + style.spacing.menu_spacing + frame.total_margin().top
    );
}
