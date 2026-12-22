use crate::panel_test_support::TestPass as _;
use super::super::{Surface, View as _};
use super::*;
use std::time::Duration;
fn env(now: Instant) -> SurfaceEnv<'static> {
    SurfaceEnv::quiet(now)
}

#[test]
fn the_capture_hook_reads_the_stated_input_not_the_environment() {
    let now = Instant::now();
    let ctx = egui::Context::default();
    for (value, message, undo) in [
        ("plain", "Workspace saved.", false),
        ("undo", "Trend line deleted.", true),
    ] {
        quantick_feed::hooks::captured::set_on_this_thread(Some(&[("QUANTICK_TOAST", value)]));
        let mut registry = super::super::Surfaces::default();
        let _ = ctx.test_pass(Default::default(), |ctx| {
            assert_eq!(
                registry.draw_all(ctx, &env(now)),
                SurfaceResponse::default()
            );
        });
        assert_eq!(registry.toast.model_state.message(), Some(message));
        assert_eq!(registry.toast.model_state.offers_undo(), undo);
        assert_eq!(registry.toast.view.undo_rect().is_some(), undo);
        // The first Area pass measures layout; its hook/state assertions above
        // still precede the first visible paint. Keep time fixed for that paint.
        let output = ctx.test_pass(Default::default(), |ctx| {
            assert_eq!(
                registry.draw_all(ctx, &env(now)),
                SurfaceResponse::default()
            );
        });
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == message)));
        let _ = ctx.test_pass(Default::default(), |ctx| {
            registry.draw_all(ctx, &env(now + Duration::from_secs(8)));
        });
        assert_eq!(
            registry.toast.model_state.message(),
            None,
            "hook and Tick share a time coordinate and hook runs once"
        );
    }
    quantick_feed::hooks::captured::set_on_this_thread(Some(&[]));
    let mut unstated = new();
    assert_eq!(unstated.view.apply_env_hook(&env(now)), None);
    quantick_feed::hooks::captured::set_on_this_thread(None);
    assert_eq!(
        unstated.model_state.message(),
        None,
        "an unstated input is unset"
    );
}

#[test]
fn only_an_undoable_act_paints_the_button() {
    let ctx = egui::Context::default();
    let now = Instant::now();

    let mut plain = new();
    note(&mut plain, "Drawings cleared.", now);
    let _ = ctx.test_pass(Default::default(), |ctx| {
        plain.draw(ctx, &env(now));
    });
    assert!(plain.view.undo_rect().is_none());

    let mut undoable = new();
    note_with_undo(&mut undoable, "Trend line deleted.", now, vec![(0, Default::default())]);
    let _ = ctx.test_pass(Default::default(), |ctx| {
        undoable.draw(ctx, &env(now));
    });
    assert!(undoable.view.undo_rect().is_some());
}

#[test]
fn an_untouched_toast_asks_the_host_for_nothing() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut surface = new();
    note_with_undo(&mut surface, "Trend line deleted.", now, vec![(0, Default::default())]);
    let mut response = SurfaceResponse::default();
    let _ = ctx.test_pass(Default::default(), |ctx| {
        response = surface.draw(ctx, &env(now));
    });
    assert_eq!(response, SurfaceResponse::default());
}

#[test]
fn supplied_times_before_the_anchor_and_backwards_ticks_preserve_deadlines() {
    let now = Instant::now();
    for note_before_anchor in [false, true] {
        let mut surface = new();
        let first = surface.view.time(now);
        surface.update(Intent::Tick(first));
        let shown = if note_before_anchor {
            now - Duration::from_secs(1)
        } else {
            now
        };
        note(&mut surface, "saved", shown);
        let backwards = surface.view.time(shown - Duration::from_secs(1));
        surface.update(Intent::Tick(backwards));
        assert_eq!(surface.model_state.message(), Some("saved"));
        let before = surface
            .view
            .time(shown + Duration::from_secs(8) - Duration::from_nanos(1));
        surface.update(Intent::Tick(before));
        assert_eq!(surface.model_state.message(), Some("saved"));
        let deadline = surface.view.time(shown + Duration::from_secs(8));
        surface.update(Intent::Tick(deadline));
        assert_eq!(surface.model_state.message(), None);
    }
}

#[test]
fn a_toast_with_nothing_to_press_leaves_the_pointer_to_what_is_under_it() {
    let now = Instant::now();
    for (offers_undo, takes_pointer) in [(false, false), (true, true)] {
        let ctx = egui::Context::default();
        let mut toast = new();
        if offers_undo {
            note_with_undo(&mut toast, "Line deleted.", now, vec![(0, Default::default())]);
        } else {
            note(&mut toast, "Line deleted.", now);
        }
        // The first Area pass measures, the second paints.
        let mut output = None;
        for _ in 0..2 {
            output = Some(ctx.test_pass(Default::default(), |ctx| {
                toast.draw(ctx, &env(now));
            }));
        }
        let shapes = output.expect("a painted pass").shapes;
        let text = shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.visual_bounding_rect().center()),
            _ => None,
        });
        let under = ctx.layer_id_at(text.expect("the toast's words"));
        let toast_takes_it = under.is_some_and(|layer| layer.order == egui::Order::Foreground);
        assert_eq!(toast_takes_it, takes_pointer, "{offers_undo}: {under:?}");
    }
}
