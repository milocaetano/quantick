use eframe::egui;
use quantick_shell_runtime::plugin_panel::Shown;
use quantick_ui_model::plugin_panel::read;
use serde_json::json;

use crate::panel_test_support::TestPass as _;

#[test]
fn nothing_a_plugin_draws_ends_the_program() {
    let long = "long ".repeat(4_000);
    let mut shapes = Vec::new();
    let sizes = [(40.0, 20.0), (0.0, 0.0), (-40.0, -20.0), (1e9, 1e9)];
    for (row, (w, h)) in sizes.into_iter().enumerate() {
        let y = row * 24;
        for text in ["ok", "", long.as_str()] {
            shapes.extend([
                json!(["box", 0, y, w, h, "panel"]),
                json!(["line", 0, y, w, h, "dim", true]),
                json!(["text", 0, y, w, text, "text"]),
                json!(["press", 0, y, w, h, "same", text]),
                json!(["input", 0, y, w, h, "same", text, text]),
                json!(["choice", 0, y, w, h, "same", text, [text], text]),
                json!(["choice", 0, y, w, h, "none", "", [], ""]),
                json!(["box", ["plot", w], y, w, h, "#ff000080", w]),
                json!(["line", ["edge", h], y, w, h, "dim", true, w, w, h]),
                json!(["circle", ["end", w], y, w, "bad", "text", w]),
                json!(["polygon", [[0, y], [w, y], [w, h]], "dim"]),
                json!(["polygon", [[w, y], [0, y]], "dim"]),
                json!(["plate", w, y, text, "text", "bad", { "right": true, "above": true, "edge": "dim" }]),
                json!(["plate", h, y, text, "#ffffff", "#000000", { "mono": true }]),
            ]);
        }
    }
    let answer = json!({ "shapes": shapes, "height": 200 });
    let drawing = read(&answer, 16.0);
    // Left out: an edge only a mark knows, and a polygon of two points or one
    // that is not convex.
    assert_eq!(drawing.unknown, ["box", "line", "circle", "polygon"]);
    let mut shown = Shown::default();
    shown.drawing.clone_from(&drawing);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 600.0));
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let output = ctx.panel_pass(input, |ui| super::show(ui, &shown));
        let _ = ctx.tessellate(output.shapes, output.pixels_per_point);
    }
}

#[test]
fn a_field_sends_what_was_typed_when_it_is_left() {
    use egui::Key::{Enter, Escape, Tab};
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let away = egui::pos2(50.0, 500.0);
    let typed = Some(Some("512".to_owned()));
    // The window need not be the one in front for its field to be typed in.
    let cases = [
        ("Enter, the window behind", false, vec![key(Enter)], &typed),
        ("Enter", true, vec![key(Enter)], &typed),
        ("Tab", true, vec![key(Tab)], &typed),
        ("Escape", true, vec![key(Escape)], &None),
        (
            "a click elsewhere",
            true,
            vec![button(away, true), button(away, false)],
            &typed,
        ),
    ];
    for (leaving, focused, events, sent) in cases {
        let answer =
            json!({ "shapes": [["input", 100, 0, 120, 20, "stop", "5", "Stop"]], "height": 24 });
        let mut shown = Shown::default();
        shown.drawing = read(&answer, 16.0);
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 600.0));
        let pass = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                focused,
                events,
                ..Default::default()
            };
            // Another window may take Escape before this panel is painted.
            let _ = ctx.panel_pass(input, |ui| {
                ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Escape));
                super::show(ui, &shown);
            });
        };
        pass(Vec::new());
        let id = egui::Id::unique(("plugin-panel", "stop"));
        let field = ctx.read_response(id).expect("the field").rect;
        let at = field.right_center() - egui::vec2(4.0, 0.0);
        pass(vec![egui::Event::PointerMoved(at), button(at, true)]);
        pass(vec![button(at, false)]);
        for text in ["1", "2"] {
            pass(vec![egui::Event::Text(text.into())]);
            pass(Vec::new());
        }
        pass(events);
        pass(Vec::new());
        pass(Vec::new());
        let acted: Vec<_> = shown.acted().into_iter().map(|(_, value)| value).collect();
        assert_eq!(acted, sent.iter().cloned().collect::<Vec<_>>(), "{leaving}");
    }
}
