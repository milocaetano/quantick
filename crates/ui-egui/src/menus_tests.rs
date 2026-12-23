use super::*;
use crate::event_test_support::{pointer_button, press_at};

/// A menu button holding a checkbox, and the rects its last frame laid out.
struct Menu {
    on: bool,
    button: egui::Rect,
    checkbox: Option<egui::Rect>,
}

fn harness() -> egui_kittest::Harness<'static, Menu> {
    egui_kittest::Harness::builder()
        .with_size(egui::vec2(400.0, 300.0))
        .with_max_steps(0)
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, menu: &mut Menu| {
                // Off the screen's edge, which would push the menu right.
                ui.horizontal(|ui| {
                    ui.add_space(40.0);
                    let shown = button(ui, egui::Button::new("Symbols"), |ui| {
                        ui.checkbox(&mut menu.on, "BTCUSDT").rect
                    });
                    (menu.button, menu.checkbox) = (shown.response.rect, shown.inner);
                });
            },
            Menu {
                on: false,
                button: egui::Rect::NOTHING,
                checkbox: None,
            },
        )
}

/// A frame per entry of `frames`, each carrying that entry's events.
fn frames(h: &mut egui_kittest::Harness<'_, Menu>, frames: Vec<Vec<egui::Event>>) {
    for events in frames {
        h.input_mut().events.extend(events);
        h.step();
    }
}

/// The button clicked open, with a frame to lay the menu out.
fn opened() -> egui_kittest::Harness<'static, Menu> {
    let mut h = harness();
    let at = h.state().button.center();
    let click = vec![egui::Event::PointerMoved(at), pointer_button(at, true)];
    frames(&mut h, vec![click, vec![pointer_button(at, false)], vec![]]);
    assert!(
        h.state().checkbox.is_some(),
        "a click on the button opens it"
    );
    h
}

#[test]
fn a_press_outside_closes_the_menu_and_its_button_does_not_reopen_it() {
    let mut h = opened();
    let inside = h.state().checkbox.expect("open").center();
    frames(&mut h, vec![press_at(inside, true), vec![]]);
    assert!(h.state().checkbox.is_some(), "a press inside keeps it");
    let mut h = opened();
    let away = egui::pos2(390.0, 290.0);
    let down = vec![egui::Event::PointerMoved(away), pointer_button(away, true)];
    frames(&mut h, vec![down, vec![]]);
    assert!(h.state().checkbox.is_none(), "closed on the press");
    let mut h = opened();
    let at = h.state().button.center();
    let down = vec![egui::Event::PointerMoved(at), pointer_button(at, true)];
    frames(&mut h, vec![down, vec![pointer_button(at, false)], vec![]]);
    assert!(h.state().checkbox.is_none(), "the button toggles it shut");
}

/// 0.29's placement: `menu_spacing` below the button, the first item's text
/// under the button's.
#[test]
fn the_menu_opens_below_the_button_with_its_items_aligned_to_it() {
    let h = opened();
    let style = h.ctx.global_style();
    let frame = egui::Frame::menu(&style);
    let (symbols, checkbox) = (h.state().button, h.state().checkbox.expect("open"));
    assert_eq!(checkbox.left(), symbols.left());
    assert_eq!(
        checkbox.top(),
        symbols.bottom() + style.spacing.menu_spacing + frame.total_margin().top
    );
}
