use super::*;
use crate::panel_test_support::TestPass as _;
use quantick_ui_model::{HostEffect, Slot};

mod env_fixture;

fn note() -> Drawing {
    let tool = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.holds_text())
        .unwrap();
    let mut store = crate::drawings::Drawings::default();
    store.place_on(
        tool,
        &quantick_drawings::DrawingBand::Price,
        quantick_drawings::ChartPoint::at(1.0, 10.0),
    );
    store.items()[0].clone()
}

#[test]
fn catalog_passes_commit_original_inline_target_once_before_queued_menu() {
    let mut owner = new_owner();
    let drawing = note();
    assert!(owner.edit().begin_inline_text_edit(7, PaneSide::Flow, 3, &drawing));
    owner.edit().ask_from_menu(
        42,
        DrawingChromeAsk {
            record_inline_edit: Some(Box::new(DrawingEdit {
                tab: 99,
                side: PaneSide::Flow,
                index: 8,
                before: drawing,
            })),
            manager_delete: Some(8),
            ..Default::default()
        },
    );
    let presets = quantick_drawings::presets::PresetStore::load_from(std::path::Path::new(
        "missing-drawing-chrome-test-presets.toml",
    ));
    let store = crate::drawings::Drawings::default();
    let mut env = DrawingEnv::fixture(&store, &presets);
    (env.facts.pane_id, env.facts.tab) = (42, 8);
    let ctx = egui::Context::default();
    let mut effects = DrawingChromeAsk::default();
    let mut original_commits = 0;
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        for (slot, floating) in [
            (Slot::PinnedInspector, false),
            (Slot::DrawingChrome, true),
            (Slot::DrawingChrome, true),
        ] {
            owner.with_pass(
                slot,
                |response| {
                    for effect in response.model_effects {
                        let HostEffect::DrawingChrome(ask) = effect else {
                            panic!("drawing effect expected")
                        };
                        original_commits += usize::from(
                            ask.record_inline_edit
                                .as_ref()
                                .is_some_and(|edit| edit.tab == 7),
                        );
                        effects.merge(ask);
                    }
                },
                |view, session| match floating {
                    true => view.paint_pass(session.reborrow(), ctx, &env, None, None),
                    false => ctx.root_ui(|ui| {
                        view.paint_pass(session.reborrow(), ctx, &env, None, Some(ui));
                    }),
                },
            );
        }
    });
    assert_eq!(original_commits, 1);
    let committed = effects.record_inline_edit.unwrap();
    assert_eq!(
        (committed.tab, committed.index),
        (7, 3),
        "inline close precedes queued menu effects"
    );
    assert_eq!(effects.manager_delete, Some(8));
    assert!(effects.content_editing_changed);
    assert_eq!(owner.edit().content_editing_target(), None);
    assert_eq!(owner.menu_target(), None);
}

#[test]
fn pinned_inspector_borrowed_dispatch_shares_the_floating_owner() {
    use crate::surfaces::BorrowedSurfaceEnv;
    use crate::surfaces::probe_catalog::{Surfaces, probe_view};
    let mut surfaces = Surfaces::default();
    surfaces.first.view.borrows = true;
    surfaces.first.view.panel = Some(probe_view::top_panel);
    let drawing = note();
    let presets = quantick_drawings::presets::PresetStore::load_from(std::path::Path::new(
        "missing-pinned-borrowed-presets.toml",
    ));
    let store = crate::drawings::Drawings::default();
    let mut env = DrawingEnv::fixture(&store, &presets);
    (env.facts.pane_id, env.facts.tab) = (42, 7);
    env.selected = Some(SelectedDrawing {
        index: 3,
        drawing: &drawing,
    });
    let ctx = egui::Context::default();
    let pass = |surfaces: &mut Surfaces, env: &DrawingEnv<'_>| {
        let mut response = crate::surfaces::SurfaceResponse::default();
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            let mut borrowed = BorrowedSurfaceEnv::Drawings(env);
            response = crate::panel_test_support::in_root(ctx, |target| {
                surfaces.draw_slot_unscoped_with_env(
                    Slot::PinnedInspector,
                    target,
                    Some(&mut borrowed),
                )
            });
        });
        response
    };
    // Closing this real row must never prevent another registered row from painting.
    let closed = pass(&mut surfaces, &env);
    assert!(surfaces.first.view.rect.is_some());
    assert_eq!(surfaces.first.view.observed, Some(true));
    let mut probes = closed.model_effects;
    probes.retain(|effect| matches!(effect, HostEffect::PaperPanel(_)));
    assert_eq!(
        probes,
        [
            probe_view::asked(probe_view::FIRST, 1),
            probe_view::asked(probe_view::RETURNED, 1),
        ],
        "session and returned host output each arrive once"
    );
    assert!(!surfaces.drawing_chrome.inspector_pinned());
    // Selection reaches floating chrome before the user opens and pins settings.
    let floating = |surfaces: &mut Surfaces, env: &DrawingEnv<'_>| {
        let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            surfaces.drawing_chrome.with_pass(
                Slot::DrawingChrome,
                |_| {},
                |view, session| {
                    view.paint_pass(session.reborrow(), ctx, env, None, None);
                },
            );
        });
    };
    floating(&mut surfaces, &env);
    surfaces.drawing_chrome.edit().set_inspector_pinned(true);
    surfaces.drawing_chrome.edit().set_inspector_open(true);
    let _ = pass(&mut surfaces, &env);
    assert_eq!(
        surfaces
            .drawing_chrome
            .model_state
            .core
            .shared
            .last_selection,
        Some(3)
    );
    let panel = crate::panel_test_support::root_panel_rect(
        &ctx,
        egui::Id::unique((ctx.viewport_id(), "drawing_inspector_panel")),
    )
    .expect("the registered inspector reserves its native panel geometry");
    assert!(panel.width() >= INSPECTOR_MIN_WIDTH_PX);
    // The unchanged floating pass reads the very state the borrowed pass updated.
    floating(&mut surfaces, &env);
    assert!(surfaces.drawing_chrome.inspector_pinned());
    assert!(surfaces.drawing_chrome.inspector_open());
    assert_eq!(
        surfaces
            .drawing_chrome
            .model_state
            .core
            .shared
            .last_selection,
        Some(3)
    );
    env.selected = None;
    let _ = pass(&mut surfaces, &env);
    // The later floating context bar owns selection-change closure.
    floating(&mut surfaces, &env);
    assert!(!surfaces.drawing_chrome.inspector_open());
    assert!(surfaces.first.view.rect.is_some());
    assert_eq!(surfaces.first.view.observed, Some(false));
}
