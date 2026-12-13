use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;

/// The overlay's control when no roll is on offer: the popup's own word.
const RECONNECT_LABEL: &str = "Reconnect";

fn words(reconnect: bool) -> OverlayWords {
    OverlayWords {
        verb: "No connection to",
        meta: "Replay · never connected".to_owned(),
        reconnect,
    }
}

/// The named stack, read off what egui actually paints: the chart first,
/// then the overlay and the slot, then a menu on top of them all.
#[test]
fn the_chart_loading_and_a_menu_paint_in_the_named_order() {
    const CHART: egui::Color32 = egui::Color32::from_rgb(1, 2, 3);
    const MENU: egui::Color32 = egui::Color32::from_rgb(4, 5, 6);
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let output = ctx.test_pass(
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                ui.painter().rect_filled(screen, 0.0, CHART);
                let _ = draw_overlay(ui, screen, "X", &words(false), RECONNECT_LABEL, (0, 1));
                let slot = Slot {
                    job: false,
                    text: "the slot",
                    glyph: JOB_GLYPH,
                };
                draw_slot(ui, screen.right(), screen, &slot, None);
            });
            let menu = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("menu"));
            ctx.layer_painter(menu).rect_filled(screen, 0.0, MENU);
        },
    );
    let at = |wanted: &dyn Fn(&egui::Shape) -> bool| {
        output
            .shapes
            .iter()
            .position(|clipped| wanted(&clipped.shape))
            .expect("painted")
    };
    let filled = |fill| move |shape: &egui::Shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == fill);
    let chart = at(&filled(CHART));
    let menu = at(&filled(MENU));
    let overlay = at(&|shape| matches!(shape, egui::Shape::Mesh(_)));
    let slot =
        at(&|shape| matches!(shape, egui::Shape::Text(text) if text.galley.job.text == "the slot"));
    assert!(
        chart < overlay && overlay < menu,
        "{chart} {overlay} {menu}"
    );
    assert!(chart < slot && slot < menu, "{chart} {slot} {menu}");
    // The logo's flying cells cross over the words, never under them.
    let words = (0..output.shapes.len())
        .filter(|&index| matches!(output.shapes[index].shape, egui::Shape::Text(_)))
        .filter(|&index| index < menu && index != slot);
    assert!(words.clone().count() >= 2, "the title and the meta line");
    assert!(
        words.into_iter().all(|index| index < overlay),
        "words, then the logo"
    );
}

/// The asset has no plate: the logo is cells, not a filled square.
#[test]
fn the_logo_samples_a_plate_less_asset() {
    let (alpha, side) = logo_alpha();
    let shatter = quantick_chart::logo_shatter::Shatter::new(800.0, 600.0, alpha, *side, 1);
    let grid = (600.0 * 0.42 / shatter.cell_px()).ceil() as usize;
    assert!(!shatter.is_empty());
    assert!(
        shatter.len() < grid * grid / 2,
        "a plate would fill the square: {} cells of {}",
        shatter.len(),
        grid * grid
    );
}

/// A press on the control is an answer; the same press beside it is not.
#[test]
fn the_overlay_control_answers_a_real_press() {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let press_at = |source: &str, at: Option<egui::Pos2>| {
        let ctx = egui::Context::default();
        let mut appearance = quantick_appearance::Appearance::default();
        appearance.apply(source).unwrap();
        crate::theme::sync(&ctx, &appearance);
        let frame = |events: Vec<egui::Event>| {
            let mut answer = (None, false);
            let _ = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show_in_root(ctx, |ui| {
                        answer = draw_overlay(
                            ui,
                            ui.max_rect(),
                            "X",
                            &words(true),
                            RECONNECT_LABEL,
                            (0, 1),
                        );
                    });
                },
            );
            answer
        };
        let control = frame(Vec::new()).0.expect("laid out");
        let at = at.unwrap_or(control.center());
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = frame(vec![egui::Event::PointerMoved(at)]);
        let _ = frame(vec![button(true)]);
        let result = frame(vec![button(false)]);
        assert_eq!(
            result.0,
            Some(control),
            "painting never moves the hit region"
        );
        (control, result.1)
    };
    let dark = press_at(quantick_appearance::DARK, None);
    let light = press_at(quantick_appearance::LIGHT, None);
    assert!(dark.1 && light.1);
    assert_eq!(
        dark.0, light.0,
        "Light and Dark offer the same reconnect target"
    );
    for source in [quantick_appearance::DARK, quantick_appearance::LIGHT] {
        assert!(!press_at(source, Some(egui::pos2(20.0, 20.0))).1);
    }
}
