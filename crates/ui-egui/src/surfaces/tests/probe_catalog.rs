//! The registry macro run over a small test-only list: two probe rows around
//! shipped ones. It proves what the macro does with order, slots, scopes,
//! hooks and lent domains, so the shipped catalog lists product surfaces only.
#![allow(
    dead_code,
    reason = "the macro writes the whole registry; no test reads its `widgets`"
)]
use super::*;
use crate::panel_test_support::{
    ShowInRoot as _, TestPass as _, in_root, rest_of, root_panel_rect,
};
use probe_view::{FIRST, RETURNED, SECOND, asked};
use quantick_ui_model::Slot;

mod overlay_order;
pub(crate) mod probe_view;

register_surfaces! {
    modules {}
    models {
        strategy_popup: StrategyPopup => strategy_popup = "strategy_popup.rs", strategy_popup = "strategy_popup.rs", strategy_popup::effects, LeadingOverlay, Local;
        toast: Toast => toast = "toast.rs", toast = "toast.rs", toast::effects, Overlay, Local;
        script_editor: ScriptEditor => script_editor = "script_editor.rs", script_editor = "script_editor.rs", script_editor::effects, Overlay, Local;
        toolrail: ToolRail => tool_rail = "tool_rail.rs", toolrail = "../toolrail/mod.rs", toolrail::effects, EdgePanels, Local;
        first: First => probe = "probe.rs", probe_view = "tests/probe_view.rs", probe_view::first, Overlay | TitleBar | MenuBar | TabStrip | MenuDialogs | EditorDialogs | EarlyEdgePanels | LateEdgePanels | PinnedInspector, Host;
        access_panel: AccessPanel => access_panel = "access_panel.rs", access_panel = "access_panel.rs", access_panel::effects, MenuDialogs, Local;
        dock: Dock => dock = "dock.rs", dock = "dock.rs", dock::effects, LateEdgePanels | FrameTailPaperPanels, Local;
        drawing_chrome: DrawingChrome => drawing_chrome = "drawing_chrome.rs", drawing_chrome = "drawing_chrome/mod.rs", drawing_chrome::effects, PinnedInspector | DrawingChrome, Local;
        second: Second => probe = "probe.rs", probe_view = "tests/probe_view.rs", probe_view::second, Toolbar | TitleBar | MenuBar | TabStrip | MenuDialogs | EditorDialogs | EarlyEdgePanels | LateEdgePanels | FrameTailPaperPanels, Host;
    }
}

fn screen() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))
}
fn input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(screen()),
        ..Default::default()
    }
}

#[test]
fn a_slot_paints_its_rows_in_catalog_order_and_skips_a_hidden_one() {
    for slot in [
        Slot::TitleBar,
        Slot::MenuBar,
        Slot::TabStrip,
        Slot::MenuDialogs,
        Slot::EditorDialogs,
    ] {
        let mut registry = Surfaces::default();
        let ctx = egui::Context::default();
        let draw = |registry: &mut Surfaces| {
            let target = &mut ViewContext {
                ctx: &ctx,
                ui: None,
            };
            registry.draw_slot_scoped(31, slot, target).model_effects
        };
        let first = registry.first.scoped(31).1;
        (first.enabled, first.intent) = (true, Some(1));
        registry.second.scoped(31).1.intent = Some(1);
        assert_eq!(draw(&mut registry), [asked(FIRST, 1)], "{slot:?}");
        registry.first.scoped(31).1.intent = Some(1);
        registry.second.scoped(31).1.enabled = true;
        assert_eq!(
            draw(&mut registry),
            [asked(FIRST, 2), asked(SECOND, 1)],
            "{slot:?}"
        );
    }
}

#[test]
fn a_shipped_row_paints_between_its_neighbours_whatever_its_state() {
    let mut registry = Surfaces::default();
    registry.first.view.enabled = true;
    registry.second.view.enabled = true;
    let ctx = egui::Context::default();
    let mut host = crate::control::new_access();
    // Closed, open with no host to read, then open and painted.
    for (pass, open, has_host) in [(1, false, true), (2, true, false), (3, true, true)] {
        let _ = ctx.test_pass(Default::default(), |ctx| {
            registry.access_panel.update(if open {
                quantick_ui_model::access_panel::Intent::Open
            } else {
                quantick_ui_model::access_panel::Intent::Close
            });
            let mut target = ViewContext { ctx, ui: None };
            registry.first.view.intent = Some(1);
            registry.second.view.intent = Some(1);
            let mut env = BorrowedSurfaceEnv::Access(AccessPanelEnv {
                access: has_host.then_some(&mut host),
            });
            let response = registry.draw_slot_unscoped_with_env(
                Slot::MenuDialogs,
                &mut target,
                Some(&mut env),
            );
            assert_eq!(
                response.model_effects,
                [asked(FIRST, pass), asked(SECOND, pass)]
            );
            assert_eq!(registry.access_panel.model_state.open, open);
            let painted = ctx.memory(|memory| {
                memory
                    .area_rect(egui::Id::unique("control_access_panel"))
                    .is_some()
            });
            assert_eq!(painted, open && has_host);
        });
    }
    registry.first.view.intent = Some(1);
    registry.second.view.intent = Some(1);
    let target = &mut ViewContext {
        ctx: &ctx,
        ui: None,
    };
    assert_eq!(
        registry
            .draw_slot_unscoped(Slot::MenuDialogs, target)
            .model_effects,
        [asked(FIRST, 4), asked(SECOND, 4)],
        "a pass that lends nothing still reaches both rows"
    );
}

#[test]
fn edge_panels_reserve_in_catalog_order_before_the_rail_the_dock_and_the_canvas() {
    let mut registry = Surfaces::default();
    registry.first.view.panel = Some(probe_view::left_panel);
    registry.second.view.panel = Some(probe_view::top_panel);
    registry.second.view.enabled = true;
    let ctx = egui::Context::default();
    let rail = |ctx: &egui::Context| {
        let salt = egui::Id::unique((ctx.viewport_id(), "drawing_toolbox_left"));
        root_panel_rect(ctx, salt)
    };
    let pass = |registry: &mut Surfaces, first_shown: bool| {
        registry.first.view.enabled = first_shown;
        registry.first.view.intent = Some(1);
        registry.second.view.intent = Some(1);
        let mut effects = Vec::new();
        let (mut dock, mut canvas) = (egui::Rect::NOTHING, egui::Rect::NOTHING);
        let _ = ctx.test_pass(input(), |ctx| {
            effects = in_root(ctx, |target| {
                registry.draw_slot_unscoped(Slot::EarlyEdgePanels, target)
            })
            .model_effects;
            if first_shown {
                assert!(rail(ctx).is_none(), "the drawing rail's slot has not run");
            }
            in_root(ctx, |target| {
                registry.draw_slot_unscoped(Slot::EdgePanels, target)
            });
            dock = egui::Panel::right("probe-dock")
                .frame(egui::Frame::NONE)
                .show_in_root(ctx, |_| {})
                .response
                .rect;
            canvas = rest_of(ctx);
        });
        (effects, dock, canvas)
    };

    let (effects, dock, canvas) = pass(&mut registry, true);
    assert_eq!(effects, [asked(FIRST, 1), asked(SECOND, 1)]);
    let first = registry.first.view.rect.unwrap();
    let second = registry.second.view.rect.unwrap();
    let toolbox = rail(&ctx).expect("the shipped rail reserves its panel");
    assert_eq!((first.left(), first.width()), (0.0, 37.0));
    assert_eq!((first.top(), first.bottom()), (0.0, screen().bottom()));
    assert_eq!((second.left(), second.top()), (first.right(), 0.0));
    assert_eq!(second.height(), 29.0);
    assert_eq!(
        (toolbox.left(), toolbox.top()),
        (first.right(), second.bottom())
    );
    assert_eq!(
        toolbox.width(),
        quantick_chart_interaction::tool_rail::TOOLBOX_THICKNESS_PX
    );
    assert_eq!(dock.top(), second.bottom());
    assert_eq!(
        (canvas.left(), canvas.right()),
        (toolbox.right(), dock.left())
    );
    assert_eq!(canvas.top(), second.bottom());

    let (effects, _, canvas) = pass(&mut registry, false);
    assert_eq!(effects, [asked(SECOND, 2)]);
    assert!(registry.first.view.rect.is_none());
    let second = registry.second.view.rect.unwrap();
    assert_eq!(second.left(), 0.0, "a hidden panel gives its space back");
    assert_eq!(canvas.top(), second.bottom());
    assert_eq!(registry.first.model_state, 1);
}

#[test]
fn rows_borrow_the_same_lent_account_in_turn_and_read_no_other_domain() {
    fn pass(
        registry: &mut Surfaces,
        ctx: &egui::Context,
        slot: Slot,
        mut env: Option<&mut BorrowedSurfaceEnv<'_>>,
    ) -> (Vec<HostEffect>, egui::Rect) {
        let mut effects = Vec::new();
        let mut canvas = egui::Rect::NOTHING;
        let _ = ctx.test_pass(input(), |ctx| {
            effects = in_root(ctx, |target| {
                registry.draw_slot_unscoped_with_env(slot, target, env.as_deref_mut())
            })
            .model_effects;
            canvas = rest_of(ctx);
        });
        (effects, canvas)
    }
    let mut registry = Surfaces::default();
    registry
        .dock
        .open_tab(quantick_workspace::dock::DockTab::Session);
    registry.first.view.borrows = true;
    registry.first.view.panel = Some(probe_view::left_panel);
    registry.second.view.borrows = true;
    registry.second.view.panel = Some(probe_view::top_panel);
    let ctx = egui::Context::default();
    let mut paper = crate::paper_trading::PaperTrading::new();
    for (round, initial) in [(1, false), (2, true)] {
        let mut settings = paper.cmd_trading();
        settings.enabled = initial;
        paper.set_cmd_trading(settings);
        let mut env = BorrowedSurfaceEnv::Paper(PaperPanelEnv::quiet(&mut paper));
        let (effects, canvas) = pass(&mut registry, &ctx, Slot::LateEdgePanels, Some(&mut env));
        assert_eq!(paper.cmd_trading().enabled, initial, "both rows changed it");
        assert_eq!(registry.first.view.observed, Some(initial));
        assert_eq!(registry.second.view.observed, Some(!initial));
        assert_eq!(
            effects,
            [
                asked(FIRST, round),
                asked(RETURNED, i64::from(initial)),
                asked(SECOND, round),
                asked(RETURNED, i64::from(!initial)),
            ],
            "each row's session effect, then what it returned, once"
        );
        let salt = egui::Id::unique((ctx.viewport_id(), "dock_body", 0usize));
        let dock = root_panel_rect(&ctx, salt).expect("the shipped dock paints between them");
        let first = registry.first.view.rect.unwrap();
        let second = registry.second.view.rect.unwrap();
        assert_eq!(
            first,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(37.0, 600.0))
        );
        assert_eq!(
            second,
            egui::Rect::from_min_max(egui::pos2(37.0, 0.0), egui::pos2(dock.left(), 29.0))
        );
        assert_eq!(
            canvas,
            egui::Rect::from_min_max(egui::pos2(37.0, 29.0), egui::pos2(dock.left(), 600.0))
        );
    }

    let before = paper.cmd_trading();
    let mut access = BorrowedSurfaceEnv::Access(AccessPanelEnv { access: None });
    let mut lent = BorrowedSurfaceEnv::Paper(PaperPanelEnv::quiet(&mut paper));
    for (slot, env) in [
        (Slot::LateEdgePanels, None),
        (Slot::LateEdgePanels, Some(&mut access)),
        (Slot::StatusLine, Some(&mut lent)),
    ] {
        if slot == Slot::LateEdgePanels {
            // Left over from an earlier paint: a paint without the domain drops it.
            registry.first.view.observed = Some(true);
            registry.second.view.observed = Some(true);
        }
        let (effects, canvas) = pass(&mut registry, &ctx, slot, env);
        assert!(effects.is_empty(), "{slot:?}");
        assert_eq!(canvas, screen(), "{slot:?} reserves nothing");
        for view in [&registry.first.view, &registry.second.view] {
            assert_eq!((view.observed, view.rect), (None, None));
        }
    }
    assert_eq!(paper.cmd_trading(), before);
}

#[test]
fn hook_updates_state_before_first_paint_and_runs_once() {
    let mut registry = Surfaces::default();
    registry.first.view.enabled = true;
    registry.first.view.hook_intent = Some(8);
    let ctx = egui::Context::default();
    let env = SurfaceEnv::quiet(Instant::now());
    for expected in [vec![asked(FIRST, 8)], vec![]] {
        let _ = ctx.test_pass(Default::default(), |ctx| {
            assert_eq!(registry.draw_all(ctx, &env).model_effects, expected);
        });
        assert_eq!(registry.first.view.painted, Some(8));
        assert_eq!(registry.first.model_state, 8);
    }
}

#[test]
fn host_intents_update_only_the_named_row_and_return_its_effect() {
    let mut registry = Surfaces::default();
    let response = registry.update(HostIntent::First(Box::new(8)));
    assert_eq!(response.model_effects, [asked(FIRST, 8)]);
    assert_eq!(registry.first.model_state, 8);
    assert_eq!(registry.second.model_state, 0);
    assert_eq!(*registry.first.scoped(10).0, 0);
}

#[test]
fn staged_input_paints_current_state_and_folds_each_effect_once_in_both_hosts() {
    for scoped in [false, true] {
        let mut registry = Surfaces::default();
        let view = if scoped {
            registry.first.scoped(42).1
        } else {
            &mut registry.first.view
        };
        view.staged = Some([3, 5]);
        let ctx = egui::Context::default();
        let env = SurfaceEnv::quiet(Instant::now());
        let draw = |registry: &mut Surfaces| {
            let mut response = SurfaceResponse::default();
            let _ = ctx.test_pass(Default::default(), |ctx| {
                response = if scoped {
                    let target = &mut ViewContext { ctx, ui: None };
                    registry.draw_slot_scoped(42, Slot::Overlay, target)
                } else {
                    registry.draw_all(ctx, &env)
                };
            });
            response.model_effects
        };
        assert_eq!(draw(&mut registry), [asked(FIRST, 3), asked(FIRST, 8)]);
        let (state, view) = if scoped {
            registry.first.scoped(42)
        } else {
            (&mut registry.first.model_state, &mut registry.first.view)
        };
        assert_eq!((*state, view.painted), (8, Some(3)));
        assert!(draw(&mut registry).is_empty());
    }
}

#[test]
fn scoped_catalog_keeps_panes_independent_and_reclaims_removed_owners() {
    let mut registry = Surfaces::default();
    registry.update_scoped(10, HostIntent::First(Box::new(3)));
    registry.update_scoped(10, HostIntent::Second(Box::new(0)));
    registry.update_scoped(20, HostIntent::First(Box::new(8)));
    assert_eq!(*registry.first.scoped(10).0, 3);
    assert_eq!(*registry.first.scoped(20).0, 8);
    let view = registry.first.scoped(10).1;
    (view.enabled, view.intent) = (true, Some(5));
    let ctx = egui::Context::default();
    let _ = ctx.test_pass(Default::default(), |ctx| {
        in_root(ctx, |target| {
            let mut draw = |slot: Slot| registry.draw_slot_scoped(10, slot, target).model_effects;
            assert!(draw(Slot::Toolbar).is_empty());
            assert_eq!(draw(Slot::Overlay), [asked(FIRST, 8)]);
        });
    });
    assert_eq!(*registry.first.scoped(10).0, 8);
    assert_eq!(registry.first.model_state, 0);
    registry.retain_slot_scopes(Slot::Overlay, |scope| scope == 20);
    assert_eq!(*registry.first.scoped(10).0, 0);
    assert_eq!(*registry.first.scoped(20).0, 8);
}

#[test]
fn slot_cleanup_keeps_other_owners_and_removes_closed_windows() {
    let mut registry = Surfaces::default();
    registry.first.update_scoped(10, 3);
    registry.second.update_scoped(10, 7);
    registry.second.update_scoped(20, 9);
    registry.retain_slot_scopes(Slot::PaneHeader, |_| false);
    assert_eq!(*registry.first.scoped(10).0, 3);
    assert_eq!(*registry.second.scoped(10).0, 7);
    registry.retain_slot_scopes(Slot::Toolbar, |scope| scope == 20);
    assert_eq!(*registry.first.scoped(10).0, 3);
    assert_eq!(*registry.second.scoped(10).0, 0);
    assert_eq!(*registry.second.scoped(20).0, 9);
    registry.retain_slot_scopes(Slot::Overlay, |_| false);
    assert_eq!(*registry.first.scoped(10).0, 0);
    assert_eq!(*registry.second.scoped(20).0, 9);
}

#[test]
fn a_view_is_painted_by_its_own_slots_only_and_its_intent_runs_once() {
    let mut registry = Surfaces::default();
    registry.second.view.enabled = true;
    registry.second.view.intent = Some(4);
    let ctx = egui::Context::default();
    let env = SurfaceEnv::quiet(Instant::now());
    let _ = ctx.test_pass(Default::default(), |ctx| {
        assert_eq!(registry.draw_all(ctx, &env), SurfaceResponse::default());
        in_root(ctx, |target| {
            for slot in [Slot::PinnedInspector, Slot::DrawingChrome, Slot::StatusLine] {
                let response = registry.draw_slot_unscoped(slot, target);
                assert_eq!(response, SurfaceResponse::default(), "{slot:?}");
            }
            assert_eq!(registry.second.view.painted, None);
            let response = registry.draw_slot_unscoped(Slot::Toolbar, target);
            assert_eq!(response.model_effects, [asked(SECOND, 4)]);
            assert_eq!(registry.second.view.painted, Some(0));
            assert_eq!(registry.first.model_state, 0);
            let response = registry.draw_slot_unscoped(Slot::Toolbar, target);
            assert_eq!(response, SurfaceResponse::default());
            assert_eq!(registry.second.view.painted, Some(4));
        });
    });
    assert_eq!(
        registry.second.model_state, 4,
        "painting alone never updates"
    );
}
