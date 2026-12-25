// The drawing context bar closes on any press outside it and on a lost window
// focus, and reopens only when the selected object is pressed again. The rule
// is `BarDismissal`'s; these tests prove the app feeds it the real press,
// gesture pick and focus.

use super::bare_canvas::bare_app_with_history;
use super::*;

/// A selected rectangle with its bar on screen.
fn selected_rectangle() -> AppHarness {
    let (app, _commands) = bare_app_with_history(200);
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut()
        .surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("rectangle")));
    click_at(&mut h, egui::pos2(500.0, 250.0));
    click_at(&mut h, egui::pos2(700.0, 350.0));
    h.step();
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0)
    );
    assert!(bar_shown(&h), "a selection raises the bar");
    h
}

fn bar_shown(h: &AppHarness) -> bool {
    let bar = h.state().surfaces.drawing_chrome.context_bar();
    bar.last_rect().is_some()
}

/// Pressing the rectangle's left edge, the press that reopens the bar.
fn press_the_rectangle(h: &mut AppHarness) {
    click_at(h, egui::pos2(500.0, 300.0));
    h.step();
}

#[test]
fn a_press_off_the_chart_dismisses_until_the_object_is_pressed() {
    let mut h = selected_rectangle();
    let chart = h.state().active_tab().flow_pane.frame.chart_area;
    let chart = chart.expect("the chart is laid out").egui();
    // The time axis under the chart: chrome, not the object.
    click_at(&mut h, egui::pos2(chart.center().x, chart.bottom() + 6.0));
    h.step();
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0)
    );
    assert!(!bar_shown(&h), "a press elsewhere closes the bar");
    h.step();
    assert!(!bar_shown(&h), "and it stays closed");
    press_the_rectangle(&mut h);
    assert!(bar_shown(&h), "pressing the object again reopens it");
}

#[test]
fn a_drag_on_the_canvas_dismisses_past_its_release() {
    let mut h = selected_rectangle();
    drag_on(&mut h, egui::pos2(300.0, 500.0), egui::pos2(360.0, 520.0));
    h.run_steps(2);
    assert_eq!(
        h.state().active_tab().flow_pane.drawings.selected(),
        Some(0)
    );
    assert!(!bar_shown(&h), "a pan is a press elsewhere, not a pause");
}

#[test]
fn losing_window_focus_dismisses() {
    let mut h = selected_rectangle();
    h.input_mut().focused = false;
    h.step();
    h.input_mut().focused = true;
    h.step();
    assert!(!bar_shown(&h), "a click in another window closes the bar");
    press_the_rectangle(&mut h);
    assert!(bar_shown(&h));
}
