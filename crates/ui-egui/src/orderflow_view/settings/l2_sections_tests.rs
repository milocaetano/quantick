//! The retention slider applies the value the hand lets go of, never one it
//! passes through: a lower retention erases recorded book.
use super::*;
use crate::event_test_support::{key_press, press_at};
use crate::panel_test_support::{ShowInRoot as _, TestPass as _};

const MINUTE_MS: i64 = 60_000;

/// One frame of the section under `events`; where "retention min" is painted.
fn frame(ctx: &egui::Context, config: &mut HeatmapConfig, events: Vec<egui::Event>) -> egui::Rect {
    let input = egui::RawInput {
        time: Some(ctx.input(|input| input.time) + 1.0 / 60.0),
        events,
        ..Default::default()
    };
    let output = ctx.test_pass(input, |ctx| {
        egui::CentralPanel::default().show_in_root(ctx, |ui| {
            // An open window drawn before the panel eats Escape.
            ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            let capture_grouping_draft = &mut 1.0;
            ScaleHistorySection {
                config: &mut *config,
                capture_grouping_draft,
            }
            .show(ui);
        });
    });
    (output.shapes.iter())
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "retention min" => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
        .expect("the retention slider")
}

#[test]
fn retention_applies_only_the_value_let_go() {
    let (ctx, mut config) = (egui::Context::default(), HeatmapConfig::default());
    let before = config.retention_ms;
    let label = frame(&ctx, &mut config, Vec::new());
    let rail = |x| egui::pos2(x, label.center().y);
    frame(&ctx, &mut config, press_at(rail(100.0), true));
    for x in [60.0, 100.0, 60.0, 10.0] {
        frame(&ctx, &mut config, vec![egui::Event::PointerMoved(rail(x))]);
        assert_eq!(config.retention_ms, before, "held at {x}");
    }
    // Escape ends a drag with the button still down: nothing was let go.
    frame(&ctx, &mut config, vec![key_press(egui::Key::Escape)]);
    frame(&ctx, &mut config, press_at(rail(10.0), false));
    assert_eq!(config.retention_ms, before, "escaped");

    frame(&ctx, &mut config, press_at(rail(100.0), true));
    frame(&ctx, &mut config, press_at(rail(60.0), false));
    let let_go = config.retention_ms;
    assert!((MINUTE_MS..before).contains(&let_go), "let go: {let_go}");

    // Typed: "120" is not 1 and then 12 minutes on the way.
    let value = egui::pos2(label.left() - 16.0, label.center().y);
    frame(&ctx, &mut config, press_at(value, true));
    frame(&ctx, &mut config, press_at(value, false));
    for digit in ["1", "2", "0"] {
        frame(&ctx, &mut config, vec![egui::Event::Text(digit.into())]);
        assert_eq!(config.retention_ms, let_go, "typing {digit}");
    }
    frame(&ctx, &mut config, vec![key_press(egui::Key::Enter)]);
    frame(&ctx, &mut config, Vec::new());
    assert_eq!(config.retention_ms, 120 * MINUTE_MS, "typed");
}
