use eframe::egui;
use quantick_shell_runtime::plugin_panel::Shown;
use quantick_ui_model::plugin_panel::read;
use serde_json::json;

use crate::panel_test_support_tests::TestPass as _;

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
            ]);
        }
    }
    let answer = json!({ "shapes": shapes, "height": 200 });
    let drawing = read(&answer, (300.0, 16.0), "Locks", &[]);
    assert!(drawing.unknown.is_empty(), "{:?}", drawing.unknown);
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
