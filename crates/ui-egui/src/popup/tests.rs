use super::*;
use crate::event_test_support::{key_press, pointer_button};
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

/// A pass with `events`, showing a square under each of `ids`, the later in
/// front; `ask` of each, in that order.
fn squares(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    ids: &[&str],
    ask: impl Fn(&egui::Context, &egui::Response) -> bool,
) -> Vec<bool> {
    let input = egui::RawInput {
        events,
        ..egui::RawInput::default()
    };
    let mut said = Vec::new();
    let _ = ctx.test_pass(input, |ctx| {
        said = (ids.iter().enumerate())
            .map(|(at, id)| {
                let at = egui::pos2(100.0 + 20.0 * at as f32, 100.0);
                let area = egui::Area::new(egui::Id::unique(id)).fixed_pos(at);
                let shown = area.show(ctx, |ui| ui.allocate_space(egui::vec2(50.0, 50.0)));
                ask(ctx, &shown.response)
            })
            .collect();
    });
    said
}

#[test]
fn a_press_outside_closes_but_not_one_inside_or_on_the_opening_pass() {
    let ctx = egui::Context::default();
    let closed = |at: egui::Pos2, down| {
        let events = vec![egui::Event::PointerMoved(at), pointer_button(at, down)];
        squares(&ctx, events, &["popup"], |ctx, shown| {
            dismissed(ctx, shown.layer_id, |at| shown.rect.contains(at))
        })[0]
    };
    let (inside, outside) = (egui::pos2(110.0, 110.0), egui::pos2(400.0, 400.0));
    assert!(!closed(outside, true), "the press that opened it");
    closed(outside, false);
    assert!(!closed(inside, true));
    closed(inside, false);
    assert!(closed(outside, true), "on the press, before any release");
}

#[test]
fn escape_closes_only_the_front_window_and_holds_off_earlier_readers() {
    let ctx = egui::Context::default();
    let escape = |ids: &[&str]| {
        let events = vec![key_press(egui::Key::Escape)];
        squares(&ctx, events, ids, |ctx, shown| {
            take_escape(ctx, shown.layer_id)
        })
    };
    squares(&ctx, Vec::new(), &["under", "over"], |ctx, shown| {
        take_escape(ctx, shown.layer_id)
    });
    assert!(escape_held(&ctx));
    assert_eq!(escape(&["under", "over"]), [false, true]);
}
