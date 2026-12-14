use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;

/// A strip too narrow for the bars control cuts it: the indicators button
/// after it stays whole, or a hand could not reach it.
#[test]
fn a_narrow_strip_keeps_the_indicators_button_whole() {
    let ctx = egui::Context::default();
    let mut strip = egui::Rect::NOTHING;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 200.0),
        )),
        ..Default::default()
    };
    let _ = ctx.test_pass(input, |ctx| {
        egui::CentralPanel::default().show_in_root(ctx, |ui| {
            strip = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(160.0, HEIGHT_PX));
            draw(ui, strip, 0, 0.0, |ui| {
                ui.label("Time · 1m and a long tail past the strip");
            });
        });
    });
    let button: egui::Rect = ctx
        .data(|data| data.get_temp(crate::pane_header::indicators_id(0)))
        .expect("the button drew");
    assert!(strip.contains_rect(button), "{button:?} left {strip:?}");
}
