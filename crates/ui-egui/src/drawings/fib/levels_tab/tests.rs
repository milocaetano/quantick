use super::*;
use crate::panel_test_support::{ShowInRoot as _, TestPass as _};

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// egui 0.38 reports a lost focus on two passes. The ratio field resets its
/// buffer to the old ratio on the first, so reading the second as a commit
/// typed the old ratio back over the edit the trader had just made.
#[test]
fn a_committed_ratio_is_not_reverted_on_the_pass_after() {
    let ctx = egui::Context::default();
    let mut payload = FibPayload::new(quantick_drawings::FibKind::Retracement);
    payload.levels = vec![FibLevelSpec::new(0.5), FibLevelSpec::new(1.0)];
    let pass = |payload: &mut FibPayload, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let _ = ctx.test_pass(input, |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                LevelList {
                    payload: &mut *payload,
                    earlier_edit: false,
                }
                .show(ui);
            });
        });
    };
    pass(&mut payload, Vec::new());
    // Tab past the row's checkbox to the first ratio field.
    for _ in 0..4 {
        let focused = ctx.memory(|memory| memory.focused());
        if focused.is_some_and(|id| egui::TextEdit::load_state(&ctx, id).is_some()) {
            break;
        }
        pass(
            &mut payload,
            vec![key(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        pass(&mut payload, Vec::new());
    }
    let field = ctx
        .memory(|memory| memory.focused())
        .expect("a ratio field takes focus");
    assert!(egui::TextEdit::load_state(&ctx, field).is_some());
    pass(
        &mut payload,
        vec![key(egui::Key::A, egui::Modifiers::COMMAND)],
    );
    pass(&mut payload, vec![egui::Event::Text("0.7".into())]);
    pass(
        &mut payload,
        vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
    );
    assert_eq!(payload.levels[0].ratio, 0.7);
    for _ in 0..3 {
        pass(&mut payload, Vec::new());
    }
    assert_eq!(
        payload.levels[0].ratio, 0.7,
        "the edit survives the passes after"
    );
}
