use super::*;
use crate::panel_test_support::TestPass as _;

fn frame(ctx: &egui::Context, size: egui::Vec2, run: impl FnMut(&egui::Context)) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), size)),
        ..egui::RawInput::default()
    };
    let _ = ctx.test_pass(input, run);
}

const ID: &str = "settings-under-test";

/// A settings window `height` tall, centred, with an optional top panel
/// and an optional position a drag left behind.
fn show(ctx: &egui::Context, height: f32, toolbar: bool, dragged: Option<egui::Pos2>) {
    if toolbar {
        ctx.root_ui(|ui| {
            egui::Panel::top("toolbar")
                .exact_size(100.0)
                .show(ui, |_| {});
            note_panel_room(ui);
        });
    }
    let mut window = centred(egui::Window::new("Settings"), egui::Id::unique(ID), ctx);
    if let Some(at) = dragged {
        window = window.current_pos(at);
    }
    window.show(ctx, |ui| {
        ui.set_min_size(egui::vec2(320.0, height));
    });
}

fn rect(ctx: &egui::Context) -> egui::Rect {
    ctx.memory(|memory| memory.area_rect(egui::Id::unique(ID)))
        .expect("the window was laid out")
}

/// The rule, at every window size the app allows: centred and fully on
/// screen. A fixed point would be the centre of exactly one window.
#[test]
fn settings_windows_open_centred_and_on_screen() {
    for size in [
        egui::vec2(1920.0, 1080.0),
        egui::vec2(1500.0, 900.0),
        egui::vec2(900.0, 560.0),
    ] {
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, size, |ctx| show(ctx, 240.0, false, None));
        }
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let opened = rect(&ctx);
        assert!(screen.contains_rect(opened), "{size:?}: {opened:?}");
        assert!(
            opened.center().distance(screen.center()) < 2.0,
            "{size:?}: centred, not cornered {opened:?}"
        );
    }
}

/// The panels are excluded: a top panel pushes the centre down by half
/// its height, so the window centres in the room actually left.
#[test]
fn the_centre_is_measured_in_the_room_the_panels_leave() {
    let ctx = egui::Context::default();
    let size = egui::vec2(1200.0, 800.0);
    for _ in 0..3 {
        frame(&ctx, size, |ctx| show(ctx, 240.0, true, None));
    }
    let room = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), size.to_pos2());
    assert!(
        rect(&ctx).center().distance(room.center()) < 2.0,
        "{:?}",
        rect(&ctx)
    );
}
