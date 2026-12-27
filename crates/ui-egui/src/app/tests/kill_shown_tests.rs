//! The window says for as long as it is on that the kill switch is on, in
//! the toolbar, the status line and the Trading panel, and nothing moves for
//! it. The words are `quantick_paper::route::KillNotice`'s, tested there.
use quantick_ui_model::dock::Intent;
use quantick_workspace::dock::DockTab;

use super::*;

/// Where the chart's foot and the panel's entry buttons are painted.
fn places(h: &AppHarness) -> (egui::Rect, Vec<egui::Pos2>) {
    let texts = painted_texts_at(h.output()).into_iter();
    // The toolbar's pair, above, gains a padlock beside its words.
    let pair = texts.filter(|(text, at)| matches!(&**text, "BUY 1" | "SELL 1") && at.y > 80.0);
    let pair: Vec<_> = pair.map(|(_, at)| at).collect();
    assert_eq!(pair.len(), 2, "the panel's BUY and SELL");
    (layout_foot(h, PaneSide::Flow).rect, pair)
}

#[test]
fn the_kill_switch_is_said_at_every_width_and_moves_neither_the_chart_nor_buy_and_sell() {
    let (mut app, _commands) = app_with_history(4);
    app.surfaces.dock.update(Intent::OpenTab(DockTab::Trading));
    let mut h = app_harness(app, egui::vec2(360.0, 760.0));
    // Ascending: the panel remembers how narrow it was.
    let widths = [360.0, 580.0, 700.0, 1140.0, 1500.0];
    let at = |h: &mut AppHarness, width: f32| {
        h.set_size(egui::vec2(width, 760.0));
        h.run_steps(3);
        places(h)
    };
    let before = widths.map(|width| at(&mut h, width));
    let keys = egui::Modifiers::CTRL | egui::Modifiers::SHIFT | egui::Modifiers::COMMAND;
    h.key_press_modifiers(keys, egui::Key::K);
    h.run_steps(2);
    for (width, before) in widths.into_iter().zip(before) {
        assert_eq!(at(&mut h, width), before, "nothing moves at {width}");
        let texts = painted_text(h.output());
        let said = |words: &str| texts.iter().any(|text| text.starts_with(words));
        assert!(said("kill switch on"), "status line at {width}");
        assert!(
            said("Kill switch on: orders are blocked."),
            "panel at {width}"
        );
        // Narrower, the toolbar shows it only while it has the room.
        assert!(said("KILL SWITCH") || width < 700.0, "toolbar at {width}");
    }
}
