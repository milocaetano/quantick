use crate::event_test_support::{key_press, pointer_button};
use crate::panel_test_support::TestPass as _;
use crate::panel_test_support::ShowInRoot as _;
use super::super::Surface as _;
use super::*;
use quantick_ui_model::alerts::DrawingChoice;
use quantick_alerts::{
    AlertBook, AlertCommand, AlertError, AlertId, DurableDrawingRef, MarketRef, Operator,
    SourceContext, TargetKind, TargetRef,
};
use quantick_control_wire::alerts::DrawingSelector;

/// An open surface; with `context`, its new draft too.
fn surface(context: Option<&Context>) -> AlertSurface {
    let mut surface = new_surface();
    let _ = surface.update(Intent::Apply(Box::new(Request {
        open: true,
        ..Request::default()
    })));
    if let Some(context) = context {
        let _ = surface.update(Intent::Create {
            context: Box::new(context.clone()),
            target: None,
        });
    }
    surface
}
fn edit(surface: &mut AlertSurface, change: impl FnOnce(&mut Draft)) {
    let mut draft = surface
        .model_state
        .draft()
        .cloned()
        .expect("a draft is open");
    change(&mut draft);
    let _ = surface.update(Intent::Edit(Box::new(draft)));
}
fn draft(surface: &AlertSurface) -> &Draft {
    surface.model_state.draft().expect("a draft is open")
}
#[cfg(test)]
mod confirmation {
    use super::*;

    pub(super) fn frame(
        surface: &mut AlertSurface,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, SurfaceResponse) {
        let book = AlertBook::default();
        let context = context();
        let env = SurfaceEnv {
            alerts: Some(&book),
            alert_context: Some(&context),
            ..SurfaceEnv::quiet(std::time::Instant::now())
        };
        let mut response = SurfaceResponse::default();
        let output = ctx.test_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                response = surface.draw(ctx, &env);
            },
        );
        (output, response)
    }

    pub(super) fn click(
        surface: &mut AlertSurface,
        ctx: &egui::Context,
        label: &str,
    ) -> SurfaceResponse {
        let _ = frame(surface, ctx, vec![]);
        let (output, _) = frame(surface, ctx, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with(label) => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("button {label} rendered"));
        frame(
            surface,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                pointer_button(pos, true),
                pointer_button(pos, false),
            ],
        )
        .1
    }

    #[test]
    fn alert_delete_requires_confirmation_and_escape_keeps_draft() {
        let ctx = egui::Context::default();
        let mut surface = surface(Some(&context()));
        edit(&mut surface, |draft| {
            draft.revision = Some(3);
            draft.spec.id = AlertId(7);
        });
        assert!(click(&mut surface, &ctx, "Delete").late().alerts.is_none());
        assert!(draft(&surface).confirming_delete);
        let (_, response) = frame(
            &mut surface,
            &ctx,
            vec![key_press(egui::Key::Escape)],
        );
        assert!(response.late().alerts.is_none());
        assert!(!draft(&surface).confirming_delete);
        assert!(click(&mut surface, &ctx, "Delete").late().alerts.is_none());
        assert!(click(&mut surface, &ctx, "Keep").late().alerts.is_none());
        assert!(!draft(&surface).confirming_delete);
        assert!(click(&mut surface, &ctx, "Delete").late().alerts.is_none());
        let response = click(&mut surface, &ctx, "Delete");
        let invokes = response.late().alert_invokes;
        let delete = AlertCommand::Delete {
            id: AlertId(7),
            expected_revision: 3,
        };
        assert_eq!(invokes, [quantick_control_handlers::alerts::invoke(delete)]);
    }
}
fn context() -> Context {
    Context {
        market: MarketRef {
            source: SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            aggregation: "tick:100".into(),
        },
        price: Some(100.0),
        utc_ms: 1_800_000_000_000,
        display_offset_minutes: 0,
        drawings: vec![],
    }
}

#[cfg(test)]
#[test]
fn alert_target_controls_keep_operators_compatible() {
    for (kind, initial, expected) in [
        (TargetKind::Channel, Operator::Crossing, Operator::Entering),
        (
            TargetKind::Rectangle,
            Operator::Crossing,
            Operator::GreaterThan,
        ),
        (
            TargetKind::Rectangle,
            Operator::LessThan,
            Operator::LessThan,
        ),
    ] {
        let ctx = egui::Context::default();
        let selector = DrawingSelector {
            tab_id: 1,
            pane_id: 2,
            drawing_id: 3,
        };
        let target = DurableDrawingRef {
            workspace: "w".into(),
            origin: "o".into(),
            pane: "p".into(),
            drawing: 3,
            incarnation: "i".into(),
        };
        let mut context = context();
        context.drawings.push(DrawingChoice {
            selector,
            target: None,
            kind,
            name: "Region fixture".into(),
        });
        let mut surface = surface(Some(&context));
        edit(&mut surface, |draft| {
            draft.spec.conditions[0].operator = initial
        });
        assert!(
            confirmation::click(&mut surface, &ctx, "Value")
                .late().alerts
                .is_none()
        );
        let request = confirmation::click(&mut surface, &ctx, "Region fixture")
            .late().alerts
            .unwrap();
        assert_eq!(request.resolve, Some(selector));
        surface.settle_target(Ok(target.clone()));
        let condition = &draft(&surface).spec.conditions[0];
        assert_eq!(condition.target, TargetRef::Drawing(target));
        assert_eq!(condition.operator, expected);
        assert!(
            confirmation::click(&mut surface, &ctx, "Region fixture")
                .late().alerts
                .is_none()
        );
        assert!(
            confirmation::click(&mut surface, &ctx, "Value")
                .late().alerts
                .is_none()
        );
        let condition = &draft(&surface).spec.conditions[0];
        assert!(matches!(condition.target, TargetRef::Value(_)));
        assert_eq!(
            condition.operator,
            if expected == Operator::Entering {
                Operator::Crossing
            } else {
                expected
            }
        );
        assert!(AlertBook::default().validate(&draft(&surface).spec).is_ok());
    }
}

/// The row's Delete asks in the list and never opens the editor.
#[test]
fn a_row_delete_is_confirmed_in_the_list() {
    let ctx = egui::Context::default();
    let mut book = AlertBook::default();
    let spec = surface(Some(&context()))
        .model_state
        .draft()
        .unwrap()
        .spec
        .clone();
    book.command(AlertCommand::Create(spec), 0).unwrap();
    let mut surface = surface(None);
    let mut click = |label: &str| {
        let mut response = SurfaceResponse::default();
        let mut frame = |events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.test_pass(input, |ctx| {
                response =
                    ctx.root_ui(|ui| draw_manager_panel(&mut surface, ui, &book, None, None));
            })
        };
        let _ = frame(vec![]);
        let output = frame(vec![]);
        let pos = (output.shapes.iter())
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with(label) => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("button {label} rendered"));
        let _ = frame(vec![
            egui::Event::PointerMoved(pos),
            pointer_button(pos, true),
            pointer_button(pos, false),
        ]);
        assert!(surface.model_state.draft().is_none(), "{label}");
        response.late().alert_invokes
    };
    assert!(click("Delete").is_empty());
    let delete = AlertCommand::Delete {
        id: AlertId(1),
        expected_revision: 1,
    };
    assert_eq!(
        click("Delete"),
        [quantick_control_handlers::alerts::invoke(delete)]
    );
}

#[cfg(test)]
#[test]
fn alert_storage_error_never_renders_an_empty_manager() {
    let ctx = egui::Context::default();
    let book = AlertBook::default();
    let mut surface = surface(None);
    for problem in [
        AlertError::UnsupportedVersion(0),
        AlertError::Invalid {
            field: "document".into(),
            reason: "malformed".into(),
        },
    ] {
        let env = SurfaceEnv {
            alerts: Some(&book),
            alert_error: Some(&problem),
            ..SurfaceEnv::quiet(std::time::Instant::now())
        };
        for _ in 0..2 {
            let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
                ctx.root_ui(|ui| draw_manager_panel(&mut surface, ui, &book, env.alert_error, None));
            });
        }
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            assert!(
                ctx.root_ui(|ui| draw_manager_panel(&mut surface, ui, &book, env.alert_error, None))
                    .late().alerts
                    .is_none()
            );
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert!(
            labels.contains(&"Alert storage is unavailable"),
            "{labels:?}"
        );
        assert!(!labels.iter().any(|text| text.starts_with("No alerts.")));
        assert!(labels.iter().any(|text| text.contains("restart Quantick")));
    }
    let env = SurfaceEnv {
        alerts: Some(&book),
        ..SurfaceEnv::quiet(std::time::Instant::now())
    };
    let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| draw_manager_panel(&mut surface, ui, &book, env.alert_error, None));
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().starts_with("No alerts."))));
}
#[test]
fn alert_surface_harness() {
    for dark in [true, false] {
        for height in [360.0, 800.0] {
            let ctx = egui::Context::default();
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let context = context();
            let book = AlertBook::default();
            let env = SurfaceEnv {
                alerts: Some(&book),
                alert_context: Some(&context),
                ..SurfaceEnv::quiet(std::time::Instant::now())
            };
            let mut surface = surface(Some(&context));
            let output = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, height),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(surface.draw(ctx, &env).late().alerts.is_none());
                },
            );
            assert!(!output.shapes.is_empty());
            assert_eq!(draft(&surface).spec.market, context.market);
            let _ = ctx.test_pass(
                egui::RawInput {
                    events: vec![key_press(egui::Key::Escape)],
                    ..Default::default()
                },
                |ctx| {
                    surface.draw(ctx, &env);
                },
            );
            assert!(surface.model_state.draft().is_none());
            assert!(
                surface.is_open(),
                "Escape returns to the manager before closing it"
            );
        }
    }
}

#[cfg(test)]
#[test]
fn alert_editor_displays_exact_threshold() {
    for value in [100.0485, 0.0000000123456789, 123456789012345.67] {
        let mut context = context();
        context.price = Some(value);
        context.market.source = SourceContext::Replay {
            recording: "C:/recordings/session/trades.csv".into(),
        };
        let book = AlertBook::default();
        let env = SurfaceEnv {
            alerts: Some(&book),
            alert_context: Some(&context),
            ..SurfaceEnv::quiet(std::time::Instant::now())
        };
        let surface = surface(Some(&context));
        let mut copy = draft(&surface).clone();
        let ctx = egui::Context::default();
        let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show_in_root(ctx, |ui| {
                let failure = env.alert_failure;
                editor::draw_editor(ui, &mut copy, None, &book, failure, &mut Vec::new());
            });
        });
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        // 0.38's DragValue paints its prefix and number as separate atoms.
        assert!(
            labels
                .windows(2)
                .any(|pair| pair == ["Value ", value.to_string().as_str()]),
            "{labels:?}"
        );
        assert!(labels.contains(&"Replay · trades.csv · TEST · tick:100"));
        assert_eq!(
            draft(&surface).spec.conditions[0].target,
            TargetRef::Value(value)
        );
    }
}

#[test]
fn alerts_parity_surface_harness() {
    for dark in [false, true] {
        for size in [egui::vec2(1280.0, 800.0), egui::vec2(640.0, 360.0)] {
            let ctx = egui::Context::default();
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let mut surface = surface(None);
            let book = AlertBook::default();
            let context = context();
            for _ in 0..3 {
                let output = ctx.test_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|ui| draw_manager_panel(&mut surface, ui, &book, None, Some(&context)));
                        assert!(
                            ctx.root_ui(|ui| ui.available_rect_before_wrap()).width() >= size.x * 0.4,
                            "manager reserves readable chart space"
                        );
                    },
                );
                assert!(!output.shapes.is_empty());
            }
        }
    }
}

/// The editor opens centred, goes where its title bar is dragged without
/// leaving the window, and stays there across its tabs.
#[test]
fn the_editor_drags_and_holds_its_place_across_tabs() {
    let ctx = egui::Context::default();
    let mut surface = surface(Some(&context()));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 800.0));
    let settle = |surface: &mut AlertSurface, events: Vec<egui::Event>| {
        let _ = confirmation::frame(surface, &ctx, events);
        for _ in 0..2 {
            let _ = confirmation::frame(surface, &ctx, vec![]);
        }
        ctx.memory(|memory| memory.area_rect(egui::Id::unique("alerts_surface")))
            .expect("the editor was laid out")
    };
    let drag = |surface: &mut AlertSurface, at: egui::Rect, by: egui::Vec2| {
        let from = egui::pos2(at.center().x, at.top() + 10.0);
        let press = vec![egui::Event::PointerMoved(from), pointer_button(from, true)];
        let _ = confirmation::frame(surface, &ctx, press);
        let _ = confirmation::frame(surface, &ctx, vec![egui::Event::PointerMoved(from + by)]);
        settle(surface, vec![pointer_button(from + by, false)])
    };
    // Past the frames that centre a window on its first opening.
    let _ = settle(&mut surface, vec![]);
    let opened = settle(&mut surface, vec![]);
    assert!(
        opened.center().distance(screen.center()) < 2.0,
        "{opened:?}"
    );
    let dragged = drag(&mut surface, opened, egui::vec2(-10.0, -40.0));
    assert!(dragged.top() < opened.top() - 20.0, "{dragged:?}");
    for subview in [
        Subview::Message,
        Subview::Notifications,
        Subview::Conditions,
    ] {
        edit(&mut surface, |draft| draft.subview = subview);
        let shown = settle(&mut surface, vec![]);
        assert!(
            shown.min.distance(dragged.min) < 1.0,
            "{subview:?}: {shown:?}"
        );
    }
    let shown = settle(&mut surface, vec![]);
    let pushed = drag(&mut surface, shown, egui::vec2(2000.0, 2000.0));
    assert!(screen.expand(1.0).contains_rect(pushed), "{pushed:?}");
}
