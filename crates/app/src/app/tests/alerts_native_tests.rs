use super::*;
use quantick_alerts::{
    AlertCommand, AlertId, AlertSpec, DeliveryOutcome, Expiration, Frequency, Notification,
    Operator, Predicate, TargetRef,
};
use quantick_control_handlers::alerts::AlertDefinitionsPort;
use quantick_control_handlers::layout::LayoutOwner as _;

/// A command through the alert owner's flush path, as a control call makes it.
fn command(
    app: &mut QuantickApp,
    command: AlertCommand,
) -> Result<quantick_alerts::CommandResult, quantick_alerts::AlertError> {
    app.workspace_calls()
        .alert_runtime()
        .command(command, crate::metrics::wall_clock_ms())
}

fn spec(app: &QuantickApp) -> AlertSpec {
    let tab = app.active_tab();
    let context =
        super::super::alerts_runtime::context(tab, &tab.flow_pane, app.runtime.tabs.active_id(), 0);
    AlertSpec {
        version: quantick_alerts::FORMAT_VERSION,
        id: AlertId(0),
        name: "Close alert".into(),
        market: context.market,
        conditions: vec![Predicate {
            operator: Operator::GreaterThan,
            target: TargetRef::Value(100.0),
        }],
        frequency: Frequency::PerBarClose,
        expiration: Expiration::Never,
        message: "Price crossed".into(),
        notification: Notification {
            popup: true,
            toast: true,
            sound: Some("beep".into()),
            sound_seconds: None,
        },
    }
}
fn ready(app: &mut QuantickApp) {
    let tab = app.active_tab_mut();
    tab.link.feed_connection = quantick_feed::FeedConnectionState::Connected;
    tab.flow_pane.spec.retain(BarSpec::Tick(1));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
}
#[test]
fn alert_end_to_end() {
    use quantick_alerts::delivery::{AlertSink, AlertState};
    use quantick_alerts::sound::Cue;
    use std::{cell::RefCell, rc::Rc};
    struct Sounds(Rc<RefCell<Vec<Cue>>>);
    impl AlertSink for Sounds {
        fn play(&mut self, cues: &[Cue]) -> Result<(), &'static str> {
            self.0.borrow_mut().extend_from_slice(cues);
            Ok(())
        }
    }
    let (mut app, events, _commands, _book) = test_app();
    ready(&mut app);
    events
        .try_send(FeedEvent::Backfilled(vec![trade(1)]))
        .unwrap();
    app.drain_tabs();
    let rule = spec(&app);
    let created = command(&mut app, AlertCommand::Create(rule)).unwrap();
    for id in 2..=4 {
        let mut print = trade(id);
        print.timestamp_ms = 2000;
        print.price = Decimal::from(102);
        events.try_send(FeedEvent::Live(print)).unwrap();
    }
    app.drain_tabs();
    let history = app.runtime.alerts.core.book.history(0, 10).unwrap();
    assert_eq!(
        history.len(),
        3,
        "each equal-timestamp close remains distinct"
    );
    assert!(
        history
            .windows(2)
            .all(|pair| pair[0].bar_sequence != pair[1].bar_sequence)
    );
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "alerts never place orders"
    );
    let sounds = Rc::new(RefCell::new(Vec::new()));
    let mut audio = AlertState {
        alerts: Box::new(Sounds(sounds.clone())),
        alert_failure: None,
    };
    super::super::alerts_runtime::play(
        &mut app.runtime.alerts,
        &mut audio,
        &mut app.surfaces.toast,
        &mut app.surfaces.agent_popup,
        std::iter::empty(),
    );
    assert!(
        !sounds.borrow().is_empty(),
        "existing sound sink receives the requested cue"
    );
    assert!(
        app.runtime
            .alerts
            .core
            .book
            .history(0, 10)
            .unwrap()
            .iter()
            .all(|event| event.delivery == DeliveryOutcome::Delivered)
    );
    let reopened =
        quantick_stores::alerts::AlertRuntime::open(app.runtime.alerts.core.store.path.clone(), 0);
    assert_eq!(reopened.book.history(0, 10).unwrap().len(), 3);
    assert_eq!(
        reopened.book.views().unwrap()[0].spec.id,
        created.id.unwrap()
    );
    assert!(
        reopened.events.is_empty(),
        "restoration never replays notifications"
    );
    let ctx = egui::Context::default();
    let mirror = open_second_tab(&mut app, &ctx, "TESTUSDT");
    ready(&mut app);
    mirror
        .events
        .try_send(FeedEvent::Backfilled((1..=4).map(trade).collect()))
        .unwrap();
    app.drain_tabs();
    mirror.events.try_send(FeedEvent::Live(trade(5))).unwrap();
    events.try_send(FeedEvent::Live(trade(5))).unwrap();
    app.drain_tabs();
    assert_eq!(
        app.runtime.alerts.core.book.history(0, 10).unwrap().len(),
        4,
        "mirrored observations do not reset or double-fire"
    );
}

#[test]
fn alert_target_binding_end_to_end() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame(&mut app, &ctx);
    let index = place_drawing(
        &mut app,
        &ctx,
        "rectangle",
        &[egui::pos2(500.0, 300.0), egui::pos2(650.0, 420.0)],
    );
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(Some(index));
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    let button = painted_text_center(&output, "Create alert").expect("drawing alert action");
    click_chart(&mut app, &ctx, button);
    run_frame(&mut app, &ctx);
    let target = app.active_tab().drawing_pane().drawings.items()[index]
        .durable_identity
        .clone()
        .unwrap();
    let selector = quantick_control_handlers::wire::alerts::DrawingSelector {
        tab_id: app.runtime.tabs.active_id(),
        pane_id: app.active_tab().drawing_pane().id,
        drawing_id: app.active_tab().drawing_pane().drawings.items()[index].id.0,
    };
    assert_eq!(
        app.workspace_calls()
            .alert_resolve_target(selector)
            .unwrap(),
        target
    );
    let mut rule = spec(&app);
    rule.conditions[0] = Predicate {
        operator: Operator::Inside,
        target: TargetRef::Drawing(target.clone()),
    };
    command(&mut app, AlertCommand::Create(rule)).unwrap();
    let reopened =
        quantick_stores::alerts::AlertRuntime::open(app.runtime.alerts.core.store.path.clone(), 0);
    assert_eq!(
        reopened.book.views().unwrap()[0].spec.conditions[0].target,
        TargetRef::Drawing(target.clone())
    );
    let saved = std::fs::read_to_string(app.layout_adapter().store.market().path()).unwrap();
    assert!(
        saved.contains(&target.incarnation),
        "UI and host share the persisted target"
    );
    // A mirror of the same source, workspace and layout carries the same target.
    let workspace = app
        .runtime
        .workspace
        .files
        .book()
        .tab_row(selector.tab_id)
        .0;
    let side = app.active_tab().drawing_side();
    let key = app
        .active_tab()
        .drawing_pane()
        .layout
        .drawings_key
        .clone()
        .unwrap();
    let symbol = app.active_tab().core.active.1.clone();
    let _mirror = open_second_tab(&mut app, &ctx, &symbol);
    run_frame(&mut app, &ctx);
    let focused = app.runtime.tabs.active_id();
    quantick_control_handlers::workspace_book::set_tab_workspace(
        &mut app.workspace_calls(),
        focused,
        &workspace,
    )
    .unwrap();
    app.layout_adapter()
        .switch_pane_layout(focused, side, key.scope.unwrap().layout)
        .unwrap();
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().drawing_pane().layout.drawings_key,
        Some(key)
    );
    let pane = app.active_tab().drawing_pane();
    let mirror_index = (pane.drawings.items().iter())
        .position(|drawing| drawing.durable_identity.as_ref() == Some(&target))
        .expect("persisted mirror carries the same target");
    app.active_tab_mut()
        .focused_pane_mut()
        .drawings
        .select(None);
    super::super::alerts_runtime::apply_alert_request(
        app.indicator_wiring(),
        crate::surfaces::alerts::Request {
            locate: Some(target),
            ..Default::default()
        },
    );
    assert_eq!(app.runtime.tabs.active_id(), focused);
    assert_eq!(
        app.active_tab().drawing_pane().drawings.selected(),
        Some(mirror_index)
    );
}

/// C9: a live print that closes a bar through an armed level reaches the
/// alert cache in `stores`, and the runtime records the trigger.
#[test]
fn live_close_reaches_the_alert_cache() {
    let (mut app, events, ..) = test_app();
    ready(&mut app);
    events
        .try_send(FeedEvent::Backfilled(vec![trade(1)]))
        .unwrap();
    app.drain_tabs();
    let rule = spec(&app);
    command(&mut app, AlertCommand::Create(rule)).unwrap();
    let mut print = trade(2);
    print.price = Decimal::from(102);
    events.try_send(FeedEvent::Live(print)).unwrap();
    app.drain_tabs();
    let history = app.runtime.alerts.core.book.history(0, 10).unwrap();
    assert_eq!(history.len(), 1, "the closing print fires once");
}

#[test]
fn alert_native_dense_tape_no_fire() {
    use crate::tab::alerts::{Observation, Observer};
    let (mut app, events, _commands, _book) = test_app();
    ready(&mut app);
    events
        .try_send(FeedEvent::Backfilled(vec![trade(1)]))
        .unwrap();
    app.drain_tabs();
    let mut rule = spec(&app);
    rule.frequency = Frequency::PerBar;
    rule.conditions[0].target = TargetRef::Value(10_000.0);
    command(&mut app, AlertCommand::Create(rule)).unwrap();
    let tab = &app.runtime.tabs[0];
    let runtime = &mut app.runtime.alerts;
    crate::tab::alerts::observe_alert_lifecycle(tab, runtime);
    let print = trade(1);
    let observation = || {
        Some(Observation {
            trade: &print,
            received_at_ms: 2000,
            close: None,
        })
    };
    runtime.pane(crate::tab::alerts::facts(&tab.flow_pane), observation());
    assert_eq!(
        runtime.core.book.views().unwrap()[0].status,
        quantick_alerts::AlertStatus::Monitoring
    );
    let before = crate::work_meter::tally();
    let started = std::time::Instant::now();
    for _ in 0..100_000 {
        runtime.pane(crate::tab::alerts::facts(&tab.flow_pane), observation());
    }
    let elapsed = started.elapsed();
    let spent = crate::work_meter::tally().since(before);
    assert_eq!(
        spent.allocs, 0,
        "cached native no-fire observations allocate nothing"
    );
    assert!(runtime.core.events.is_empty());
    // The scaffold/base observer is the unchanged unit implementation.
    let mut baseline = ();
    let base_started = std::time::Instant::now();
    for _ in 0..100_000 {
        std::hint::black_box(&mut baseline)
            .pane(crate::tab::alerts::facts(&tab.flow_pane), observation());
    }
    eprintln!(
        "alerts_native_dense_tape observations=100000 adapter_us={} scaffold_us={} allocations={} bytes={}",
        elapsed.as_micros(),
        base_started.elapsed().as_micros(),
        spent.allocs,
        spent.alloc_bytes
    );
}

#[test]
fn alert_shared_sound_batch_and_failure() {
    use quantick_alerts::delivery::{AlertSink, AlertState};
    use quantick_alerts::sound::{AlertSound, Cue};
    use std::{cell::RefCell, rc::Rc};
    struct Sounds {
        batches: Rc<RefCell<Vec<Vec<Cue>>>>,
        fail: bool,
    }
    impl AlertSink for Sounds {
        fn play(&mut self, cues: &[Cue]) -> Result<(), &'static str> {
            self.batches.borrow_mut().push(cues.to_vec());
            if self.fail {
                Err("test device refusal")
            } else {
                Ok(())
            }
        }
    }
    for fail in [false, true] {
        let (mut app, events, ..) = test_app();
        ready(&mut app);
        events
            .try_send(FeedEvent::Backfilled(vec![trade(1)]))
            .unwrap();
        app.drain_tabs();
        let rule = spec(&app);
        command(&mut app, AlertCommand::Create(rule.clone())).unwrap();
        let mut silent = rule;
        silent.notification.sound = None;
        command(&mut app, AlertCommand::Create(silent)).unwrap();
        for id in 2..=4 {
            let mut print = trade(id);
            print.price = Decimal::from(102);
            events.try_send(FeedEvent::Live(print)).unwrap();
        }
        app.drain_tabs();
        let batches = Rc::new(RefCell::new(Vec::new()));
        let mut audio = AlertState {
            alerts: Box::new(Sounds {
                batches: batches.clone(),
                fail,
            }),
            alert_failure: None,
        };
        let strategy = Cue::new(AlertSound::Question, None);
        super::super::alerts_runtime::play(
            &mut app.runtime.alerts,
            &mut audio,
            &mut app.surfaces.toast,
            &mut app.surfaces.agent_popup,
            [strategy, strategy],
        );
        assert_eq!(
            *batches.borrow(),
            vec![vec![strategy, Cue::new(AlertSound::Beep, None)]]
        );
        let history = app.runtime.alerts.core.book.history(0, 10).unwrap();
        assert_eq!(history.len(), 6);
        for event in history {
            let expected = if fail && event.spec.notification.sound.is_some() {
                DeliveryOutcome::Failed
            } else {
                DeliveryOutcome::Delivered
            };
            assert_eq!(event.delivery, expected);
        }
    }
}

#[test]
fn alert_post_close_trade_preserves_bar_budget() {
    for aggregation in [BarSpec::Tick(1), BarSpec::Volume(Decimal::ONE)] {
        for frequency in [Frequency::PerBar, Frequency::PerBarClose] {
            let (mut app, events, ..) = test_app();
            ready(&mut app);
            app.active_tab_mut().flow_pane.spec.retain(aggregation);
            app.active_tab_mut().apply_spec_changes();
            app.active_tab_mut().apply_spec_changes();
            events
                .try_send(FeedEvent::Backfilled(vec![trade(1)]))
                .unwrap();
            app.drain_tabs();
            let mut rule = spec(&app);
            rule.frequency = frequency;
            command(&mut app, AlertCommand::Create(rule)).unwrap();
            for id in 2..=4 {
                let mut print = trade(id);
                print.price = Decimal::from(102);
                events.try_send(FeedEvent::Live(print)).unwrap();
            }
            app.drain_tabs();
            let history = app.runtime.alerts.core.book.history(0, 10).unwrap();
            assert_eq!(
                history.len(),
                3,
                "{aggregation:?} {frequency:?}: post-close trades share the committed budget"
            );
            assert!(
                history
                    .windows(2)
                    .all(|pair| pair[0].bar_sequence + 1 == pair[1].bar_sequence)
            );
        }
    }
}

#[test]
fn alert_native_lifecycle_reset_and_hydration_are_silent() {
    let (mut app, events, ..) = test_app();
    ready(&mut app);
    events
        .try_send(FeedEvent::Backfilled(vec![trade(1)]))
        .unwrap();
    app.drain_tabs();
    let rule = spec(&app);
    command(&mut app, AlertCommand::Create(rule)).unwrap();
    app.active_tab_mut().link.feed_connection = quantick_feed::FeedConnectionState::Reconnecting;
    app.drain_tabs();
    assert_eq!(
        app.runtime.alerts.core.book.views().unwrap()[0].status,
        quantick_alerts::AlertStatus::Suspended(quantick_alerts::Unavailable::SourceInactive)
    );
    app.active_tab_mut().link.feed_connection = quantick_feed::FeedConnectionState::Connected;
    events.try_send(FeedEvent::Reset).unwrap();
    events
        .try_send(FeedEvent::Backfilled((1..=20).map(trade).collect()))
        .unwrap();
    app.drain_tabs();
    assert!(
        app.runtime
            .alerts
            .core
            .book
            .history(0, 10)
            .unwrap()
            .is_empty(),
        "reconnect/seek hydration never replays historical notifications"
    );
    let mut print = trade(21);
    print.price = Decimal::from(102);
    events.try_send(FeedEvent::Live(print)).unwrap();
    app.drain_tabs();
    assert!(
        app.runtime
            .alerts
            .core
            .book
            .history(0, 10)
            .unwrap()
            .is_empty(),
        "the first live close reseeds after reset; lifecycle cannot consume that baseline"
    );
    let mut print = trade(22);
    print.price = Decimal::from(102);
    events.try_send(FeedEvent::Live(print)).unwrap();
    app.drain_tabs();
    assert_eq!(
        app.runtime.alerts.core.book.history(0, 10).unwrap().len(),
        1
    );
}

/// Native C11 found the selected drawing's context bar painted over the open
/// alert editor: hovering the Trigger combo offered "Delete rectangle". The
/// bar stands down while the alert surface owns the pointer, as it already
/// does for the drawing manager, and returns when the surface closes.
#[test]
fn the_context_bar_yields_to_the_open_alert_surface() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame(&mut app, &ctx);
    let rectangle = place_drawing(
        &mut app,
        &ctx,
        "rectangle",
        &[egui::pos2(500.0, 300.0), egui::pos2(700.0, 420.0)],
    );
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(Some(rectangle));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "the selection raised the bar"
    );

    _ = quantick_control_handlers::alerts::AlertDefinitionsPort::alert_open(
        &mut app.workspace_calls().bound(),
    );
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(app.surfaces.alerts.is_open());
    assert!(!app.surfaces.alerts.is_editing());
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "the manager sidebar coexists with the selected drawing toolbar"
    );
    let _ = (app.surfaces.dock).update(quantick_ui_model::dock::Intent::Select(
        crate::dock::DockTab::Session,
    ));
    run_frame(&mut app, &ctx);
    assert!(
        !app.surfaces.alerts.is_open(),
        "another dock tab closes the manager"
    );

    app.surfaces.alerts.open_drawing(None);
    assert!(app.surfaces.alerts.is_editing());
    app.surfaces.drawing_chrome.forget_context_bar_rect();
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_none(),
        "the bar stands down while the alert surface is open"
    );

    let _ = (app.surfaces.alerts).update(quantick_ui_model::alerts::Intent::Close);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces.drawing_chrome.context_bar_rect().is_some(),
        "the bar returns once the alert surface closes"
    );
}

/// Native C11: a search matching nothing read "No alerts. Create one for a
/// price or drawing." while alerts existed. A filtered-out list says so.
#[test]
fn a_search_that_hides_every_alert_does_not_claim_there_are_none() {
    use crate::surfaces::{Surface, SurfaceEnv, alerts::Request};
    let (app, _commands) = app_with_history(200);
    let mut book = quantick_alerts::AlertBook::default();
    book.command(AlertCommand::Create(spec(&app)), 0)
        .expect("the alert is valid");
    let mut surface = crate::surfaces::alerts::new_surface();
    let open = Request {
        open: true,
        ..Request::default()
    };
    let _ = surface.update(quantick_ui_model::alerts::Intent::Apply(Box::new(open)));
    let _ = surface.update(quantick_ui_model::alerts::Intent::Search(
        "nothing matches".into(),
    ));
    let env = SurfaceEnv {
        alerts: Some(&book),
        ..SurfaceEnv::quiet(std::time::Instant::now())
    };
    let ctx = egui::Context::default();
    let mut labels = Vec::new();
    for _ in 0..3 {
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            surface.draw(ctx, &env);
            crate::surfaces::alerts::draw_manager_panel(&mut surface, ctx, &book, None, None);
        });
        labels = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
    }
    assert!(
        labels
            .iter()
            .any(|text| text == "No alerts match the search."),
        "{labels:?}"
    );
    assert!(!labels.iter().any(|text| text.starts_with("No alerts. ")));
}

/// Native C11, short window: Tab moved focus to Expiration and the footer
/// while the editor body stayed scrolled to the top, so the focused control
/// sat hidden behind the footer. Every Tab stop must be on screen.
#[test]
fn tab_keeps_the_focused_control_visible_in_a_short_alert_editor() {
    use crate::surfaces::{Surface, SurfaceEnv};
    let (app, _commands) = app_with_history(200);
    let tab = app.active_tab();
    let context =
        super::super::alerts_runtime::context(tab, &tab.flow_pane, app.runtime.tabs.active_id(), 0);
    let book = quantick_alerts::AlertBook::default();
    let mut surface = crate::surfaces::alerts::new_surface();
    surface.open_drawing(None);
    let env = SurfaceEnv {
        alerts: Some(&book),
        alert_context: Some(&context),
        ..SurfaceEnv::quiet(std::time::Instant::now())
    };
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 360.0));
    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            surface.draw(ctx, &env);
        })
    };
    for _ in 0..3 {
        frame(Vec::new());
    }
    for step in 0..9 {
        frame(vec![key_press(egui::Key::Tab)]);
        let output = frame(Vec::new());
        let footer = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Cancel" => Some(text.pos.y),
                _ => None,
            })
            .expect("the footer is drawn");
        let focused = ctx.memory(|memory| memory.focused()).expect("Tab focuses");
        let rect = ctx.read_response(focused).expect("drawn").rect;
        let in_footer = (rect.top() - footer).abs() < 8.0;
        assert!(
            in_footer || rect.bottom() <= footer,
            "Tab stop {step} at {rect:?} is hidden behind the footer at {footer}"
        );
    }
}

/// Imported observation, native delivery and shared source behavior survive integration.
#[test]
fn alerts_parity_integration() {
    alert_end_to_end();
    alert_post_close_trade_preserves_bar_budget();
    alert_native_lifecycle_reset_and_hydration_are_silent();
}

#[test]
fn alerts_parity_surface_harness() {
    alerts_manager_owns_delete_keys_in_its_viewport();
    the_context_bar_yields_to_the_open_alert_surface();
    a_search_that_hides_every_alert_does_not_claim_there_are_none();
    tab_keeps_the_focused_control_visible_in_a_short_alert_editor();
}

#[test]
fn alerts_manager_owns_delete_keys_in_its_viewport() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        for hide_strip in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _commands) = app_with_history(200);
            run_frame(&mut app, &ctx);
            let chart = egui::pos2(500.0, 300.0);
            let drawing = place_drawing(&mut app, &ctx, "horizontal-line", &[chart]);
            app.surfaces.toolrail.arm(Tool::Pointer);
            app.drawing_pane_mut().drawings.select(Some(drawing));
            _ = quantick_control_handlers::alerts::AlertDefinitionsPort::alert_open(
                &mut app.workspace_calls().bound(),
            );
            if hide_strip {
                app.surfaces.dock.toggle_visible();
            }
            run_frame(&mut app, &ctx);
            let panel = egui::containers::panel::PanelState::load(
                &ctx,
                egui::Id::new((egui::ViewportId::ROOT, "alerts_manager_panel")),
            )
            .expect("the manager has a viewport-owned panel");
            let manager = panel.rect.center();
            run_frame_with_events(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(manager), key_press(key)],
            );
            assert!(crate::dock::holds_pointer(
                &app.surfaces.dock.model_state,
                &ctx,
                true
            ));
            assert_eq!(app.drawing_pane_mut().drawings.items().len(), 1);
            assert!(app.drawing_pane_mut().drawings.selected().is_some());

            let other = egui::ViewportId::from_hash_of("alerts-other-window");
            let mut input = egui::RawInput {
                viewport_id: other,
                events: vec![egui::Event::PointerMoved(manager)],
                ..Default::default()
            };
            input.viewports.entry(other).or_default();
            let _ = ctx.run(input, |ctx| {
                assert!(
                    !crate::dock::holds_pointer(&app.surfaces.dock.model_state, ctx, true),
                    "the other viewport cannot inherit this manager's rectangle"
                );
            });
            run_frame_with_events(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(chart), key_press(key)],
            );
            assert!(
                app.drawing_pane_mut().drawings.items().is_empty(),
                "{key:?} over the chart still deletes its selected drawing"
            );
        }
    }
}
