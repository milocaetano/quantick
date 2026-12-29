//! Actual loopback admission, persistence and retry/readback proofs.
use super::*;
use quantick_control::{
    envelope::{ActorKind, ResponseOutcome},
    error::codes,
};
use quantick_control_local::client::{LocalClient, discover_in};
use quantick_control_wire::alerts as schema;
use serde_json::{Value, json};

fn connect_alerts(directory: &std::path::Path, cockpit: bool) -> LocalClient {
    let options = if cockpit {
        cockpit_test_options()
    } else {
        gateway_test_options()
    };
    discover_in(directory, &options)
        .unwrap()
        .select(None)
        .unwrap()
}

#[cfg(test)]
#[test]
fn alert_socket_reads_report_storage_failure_and_recovery() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(20);
    let directory = gateway_test_directory("alerts-storage-errors");
    let path = directory.join("alert-readback.toml");
    grant_annotate_for_test(&mut app, "all-reads,cockpit");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut observer = connect_alerts(&directory, false);
    for (document, expected) in [
        ("broken", codes::INVALID_REQUEST),
        (
            "version = 0\nnext_id = 1\nnext_event_sequence = 1\ndefinitions = []\nhistory = []\n",
            codes::VERSION_UNSUPPORTED,
        ),
    ] {
        std::fs::write(&path, document).unwrap();
        app.runtime.alerts.core = quantick_stores::alerts::AlertRuntime::open(path.clone(), 0);
        for (operation, input) in [
            (schema::LIST, json!({})),
            (schema::READ, json!({"id":1})),
            (schema::HISTORY, json!({"after":0,"limit":10})),
        ] {
            let response = remote_call(&mut app, &ctx, &mut observer, operation, input);
            assert_eq!(response_error(&response).code.as_str(), expected);
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), document);
    }
    let valid = quantick_alerts::AlertBook::default().document().unwrap();
    app.runtime.alerts.core.store.save(&valid).unwrap();
    app.runtime.alerts.core.reload(1).unwrap();
    let response = remote_call(&mut app, &ctx, &mut observer, schema::LIST, json!({}));
    assert!(
        success_result(&response)["alerts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let response = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::HISTORY,
        json!({"after":0,"limit":10}),
    );
    assert!(
        success_result(&response)["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    std::fs::remove_file(&path).unwrap();
    app.runtime.alerts.core = quantick_stores::alerts::AlertRuntime::open(path, 2);
    let response = remote_call(&mut app, &ctx, &mut observer, schema::LIST, json!({}));
    assert!(
        success_result(&response)["alerts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    disable_test_gateway(&mut app, &ctx);
}

fn draft(app: &QuantickApp) -> Value {
    let context = quantick_shell_runtime::alerts_host::context(
        app.active_tab(),
        &app.active_tab().flow_pane,
        app.runtime.tabs.active_id(),
        0,
    );
    json!({"version":1,"id":0,"name":"Socket alert","market":context.market,
        "conditions":[{"operator":"GreaterThan","target":{"Value":"100"}}],
        "frequency":"Once","expiration":"Never","message":"Socket threshold",
        "notification":{"popup":false,"toast":false,"sound":null,"sound_seconds":null}})
}

/// Retry each mutation and reconcile its single journal receipt over the socket.
fn mutation(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    client: &mut LocalClient,
    operation: &str,
    payload: Value,
    key: &str,
) -> Value {
    let before = remote_call(app, ctx, client, "events.read", json!({"start":"latest"}));
    let cursor = success_result(&before)["next_cursor"].clone();
    let first = remote_call_with_key(app, ctx, client, key, operation, payload.clone(), key);
    let receipt = success_result(&first);
    let retry = remote_call_with_key(
        app,
        ctx,
        client,
        &format!("{key}-retry"),
        operation,
        payload,
        key,
    );
    assert_eq!(first.outcome, retry.outcome);
    let page = remote_call(app, ctx, client, "events.read", json!({"cursor":cursor}));
    let result = success_result(&page);
    let events: Vec<_> = result["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == schema::CHANGED_EVENT)
        .collect();
    assert_eq!(
        events.len(),
        1,
        "{operation} has exactly one mutation receipt"
    );
    assert_eq!(events[0]["payload"]["operation"], operation);
    assert_eq!(events[0]["payload"]["request_id"], key);
    assert_eq!(events[0]["payload"]["receipt"], receipt);
    receipt
}

#[test]
fn alert_socket_crud_retry_and_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(20);
    let directory = gateway_test_directory("alerts-crud");
    grant_annotate_for_test(
        &mut app,
        "all-reads,cockpit,cockpit.layout,cockpit.alert.delete",
    );
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut observer = connect_alerts(&directory, false);
    let mut cockpit = connect_alerts(&directory, true);
    let spec = draft(&app);
    let denied = remote_call_with_key(
        &mut app,
        &ctx,
        &mut observer,
        "denied",
        schema::CREATE,
        json!({"spec":spec}),
        "denied",
    );
    assert_eq!(
        response_error(&denied).code.as_str(),
        codes::PERMISSION_DENIED
    );
    assert!(app.runtime.alerts.core.book.views().unwrap().is_empty());
    let no_key = remote_call(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::CREATE,
        json!({"spec":spec}),
    );
    assert!(matches!(no_key.outcome, ResponseOutcome::Failure { .. }));
    let valid = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::VALIDATE,
        json!({"spec":spec}),
    );
    assert_eq!(success_result(&valid), json!({"valid":true}));
    let mut invalid = spec.clone();
    invalid["conditions"][0]["operator"] = json!("Inside");
    let invalid = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::VALIDATE,
        json!({"spec":invalid}),
    );
    assert_eq!(
        response_error(&invalid).context.details.as_ref().unwrap()["field"],
        "operator"
    );
    let created = mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::CREATE,
        json!({"spec":spec}),
        "create",
    );
    let id = created["id"].clone();
    let read = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::READ,
        json!({"id":id}),
    );
    let mut saved = success_result(&read)["spec"].clone();
    saved["message"] = json!("Edited socket threshold");
    let edited = mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::EDIT,
        json!({"spec":saved,"expected_revision":created["revision"]}),
        "edit",
    );
    let stale = remote_call_with_key(
        &mut app,
        &ctx,
        &mut cockpit,
        "stale",
        schema::PAUSE,
        json!({"id":id,"expected_revision":created["revision"]}),
        "stale",
    );
    assert_eq!(
        response_error(&stale).code.as_str(),
        codes::REVISION_CONFLICT
    );
    let mut revision = edited["revision"].clone();
    for (operation, key) in [
        (schema::PAUSE, "pause"),
        (schema::RESUME, "resume"),
        (schema::REARM, "rearm"),
    ] {
        revision = mutation(
            &mut app,
            &ctx,
            &mut cockpit,
            operation,
            json!({"id":id,"expected_revision":revision}),
            key,
        )["revision"]
            .clone();
    }
    app.runtime
        .alerts
        .core
        .reload(quantick_shell_runtime::metrics::wall_clock_ms())
        .unwrap();
    let read = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::READ,
        json!({"id":id}),
    );
    assert_eq!(success_result(&read)["revision"], revision);
    assert_eq!(
        success_result(&read)["spec"]["message"],
        "Edited socket threshold"
    );
    let persisted = std::fs::read(&app.runtime.alerts.core.store.path).unwrap();
    for (operation, payload, key) in [
        (
            schema::DELETE,
            json!({"id":id,"expected_revision":revision}),
            "deny-delete",
        ),
        (schema::CLEAR_HISTORY, json!({}), "deny-clear"),
    ] {
        let denied =
            remote_call_with_key(&mut app, &ctx, &mut cockpit, key, operation, payload, key);
        assert_eq!(
            response_error(&denied).code.as_str(),
            codes::PERMISSION_DENIED
        );
    }
    assert_eq!(
        std::fs::read(&app.runtime.alerts.core.store.path).unwrap(),
        persisted
    );
    assert_eq!(app.runtime.alerts.core.book.views().unwrap().len(), 1);
    let mut options = cockpit_test_options();
    options
        .requested_scopes
        .insert(quantick_control_host::authority::permission(
            quantick_control_host::authority::COCKPIT_ALERT_DELETE_PERMISSION_ID,
        ));
    let mut cockpit = discover_in(&directory, &options)
        .unwrap()
        .select(None)
        .unwrap();
    mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::DELETE,
        json!({"id":id,"expected_revision":revision}),
        "delete",
    );
    mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::CLEAR_HISTORY,
        json!({}),
        "clear",
    );
    let list = remote_call(&mut app, &ctx, &mut observer, schema::LIST, json!({}));
    assert!(
        success_result(&list)["alerts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let history = remote_call(&mut app, &ctx, &mut observer, schema::HISTORY, json!({}));
    assert!(
        success_result(&history)["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        app.runtime.alerts.core.events.is_empty(),
        "commands never notify"
    );
    assert!(app.active_tab().paper.working_orders().is_empty());
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn alert_socket_target_binding_and_reopen() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame(&mut app, &ctx);
    // Placed by the old driver: the gateway helpers below frame on `ctx`.
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("rectangle")));
    click_chart(&mut app, &ctx, egui::pos2(500.0, 300.0));
    click_chart(&mut app, &ctx, egui::pos2(650.0, 420.0));
    run_frame(&mut app, &ctx);
    let index = app.active_tab().drawing_pane().drawings.items().len() - 1;
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(Some(index));
    run_frame(&mut app, &ctx);
    let selector = schema::DrawingSelector {
        tab_id: app.runtime.tabs.active_id(),
        pane_id: app.active_tab().drawing_pane().id,
        drawing_id: app.active_tab().drawing_pane().drawings.items()[index].id.0,
    };
    let directory = gateway_test_directory("alerts-target");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut observer = connect_alerts(&directory, false);
    let mut cockpit = connect_alerts(&directory, true);
    let denied = remote_call_with_key(
        &mut app,
        &ctx,
        &mut observer,
        "target-denied",
        schema::TARGET_RESOLVE,
        json!(selector),
        "target-denied",
    );
    assert_eq!(
        response_error(&denied).code.as_str(),
        codes::PERMISSION_DENIED
    );
    let missing = remote_call_with_key(
        &mut app,
        &ctx,
        &mut cockpit,
        "target-missing",
        schema::TARGET_RESOLVE,
        json!(schema::DrawingSelector {
            drawing_id: u64::MAX,
            ..selector
        }),
        "target-missing",
    );
    assert_eq!(
        response_error(&missing).code.as_str(),
        codes::INVALID_REQUEST
    );
    assert_eq!(
        response_error(&missing).context.details.as_ref().unwrap()["reason"],
        "missing"
    );
    let resolved = mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::TARGET_RESOLVE,
        json!(selector),
        "resolve",
    );
    let target = resolved["target"].clone();
    // The selected drawing action uses the same persistent bridge as admission.
    let output = run_frame(&mut app, &ctx);
    let button = painted_text_center(&output, ALARM).expect("selected drawing alert action");
    click_chart(&mut app, &ctx, button);
    run_frame(&mut app, &ctx);
    assert_eq!(
        json!(app.active_tab().drawing_pane().drawings.items()[index].durable_identity),
        target
    );
    let mut spec = draft(&app);
    spec["conditions"][0] = json!({"operator":"Inside","target":{"Drawing":target}});
    let created = mutation(
        &mut app,
        &ctx,
        &mut cockpit,
        schema::CREATE,
        json!({"spec":spec}),
        "drawing-create",
    );
    // Reopen both owners from their committed documents, never copying live drawings.
    app.layout_adapter().reload_layouts(
        &["layouts", "market_settings"],
        &crate::app::layout_wiring::legacy_indicator_state(),
    );
    app.runtime
        .alerts
        .core
        .reload(quantick_shell_runtime::metrics::wall_clock_ms())
        .unwrap();
    run_frame(&mut app, &ctx);
    let matches = app
        .runtime
        .tabs
        .iter_with_ids()
        .flat_map(|(_, tab)| tab.panes())
        .flat_map(|(pane, _)| pane.drawings.items())
        .filter(|drawing| json!(drawing.durable_identity) == target)
        .count();
    assert!(
        matches > 0,
        "reopened workspace retains the exact durable drawing"
    );
    let read = remote_call(
        &mut app,
        &ctx,
        &mut observer,
        schema::READ,
        json!({"id":created["id"]}),
    );
    assert_eq!(
        success_result(&read)["spec"]["conditions"][0]["target"]["Drawing"],
        target
    );
    assert!(
        app.runtime.alerts.core.events.is_empty(),
        "reopen never replays notifications"
    );
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn alerts_reference_workflows() {
    alert_socket_crud_retry_and_readback();
    alert_socket_target_binding_and_reopen();
}

#[test]
fn alerts_right_rail_entry() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(20);
    let directory = gateway_test_directory("alerts-rail");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut observer = connect_alerts(&directory, false);
    let denied = remote_call(&mut app, &ctx, &mut observer, schema::OPEN, json!({}));
    assert!(!app.surfaces.alerts.is_open());
    assert!(!response_error(&denied).message.is_empty());
    let mut operator = connect_alerts(&directory, true);
    for _ in 0..2 {
        let response = remote_call(&mut app, &ctx, &mut operator, schema::OPEN, json!({}));
        assert_eq!(success_result(&response)["open"], true);
        assert!(app.surfaces.alerts.is_open());
        assert!(app.surfaces.dock.visible());
        assert!(app.chrome_reads().alerts_open);
        let scene = crate::control::scene_snapshot(&app);
        let control = scene
            .controls
            .iter()
            .find(|control| control.control_id == schema::RAIL_CONTROL)
            .expect("visible rail registered in scene");
        assert!(control.selected);
        assert_eq!(control.capability_id.as_deref(), Some(schema::OPEN));
    }
}

/// A second press of the rail bell closes the list the first one opened.
#[test]
fn a_second_bell_press_closes_the_alert_list() {
    use crate::surfaces::{HostEffect::PaperPanel, PaperPanelEffects, SurfaceResponse};
    let (mut app, _commands) = app_with_history(20);
    let ctx = egui::Context::default();
    for (press, open) in [true, false, true].into_iter().enumerate() {
        let bell = PaperPanelEffects {
            open_alerts: true,
            ..Default::default()
        };
        let mut asked = Some(SurfaceResponse::effect_if(true, PaperPanel(bell)));
        let mut pass = ctx.run_ui(Default::default(), |ui| {
            if let Some(response) = asked.take() {
                frame_calls::settle_dock(&mut app, ui, response);
            }
        });
        pass.textures_delta.clear();
        assert_eq!(app.surfaces.alerts.is_open(), open, "press {press}");
    }
}

/// The editor's alert command leaves the same `alerts.changed` record an
/// agent's call does, signed by the trader's hand.
#[test]
fn an_alert_command_by_hand_is_journaled_like_the_agents() {
    let (mut app, _commands) = app_with_history(20);
    let input = json!({"spec":draft(&app)});
    let agent = app.run_agent_action(schema::CREATE, input).unwrap();
    let mut spec = app.runtime.alerts.core.book.views().unwrap()[0]
        .spec
        .clone();
    spec.id = quantick_alerts::AlertId(0);
    let create = quantick_alerts::AlertCommand::Create(spec);
    frame_calls::apply_late_effects(
        &mut app,
        quantick_ui_model::late_effects::LateEffects {
            alert_invokes: vec![quantick_control_handlers::alerts::invoke(create)],
            ..Default::default()
        },
    );
    let journal = app.control.control_access.as_ref().unwrap().journal();
    let events: Vec<_> = (journal.read(1, 256, 1 << 20).events.into_iter())
        .filter(|event| event.kind.as_str() == schema::CHANGED_EVENT)
        .collect();
    assert_eq!(events.len(), 2, "the agent's create and the hand's");
    let (by_agent, by_hand) = (&events[0], &events[1]);
    assert_eq!(by_agent.payload["receipt"], agent);
    assert_eq!(by_hand.payload["operation"], by_agent.payload["operation"]);
    let kind =
        |event: &quantick_control_host::journal::SemanticEvent| event.actor.as_ref().unwrap().kind;
    assert_eq!(kind(by_hand), ActorKind::HumanUi);
    assert_ne!(kind(by_agent), kind(by_hand));
    assert_eq!(app.runtime.alerts.core.book.views().unwrap().len(), 2);
    assert_eq!(app.surfaces.alerts.model_state.error(), None);
    let delete = quantick_alerts::AlertCommand::Delete {
        id: quantick_alerts::AlertId(999),
        expected_revision: 0,
    };
    frame_calls::apply_late_effects(
        &mut app,
        quantick_ui_model::late_effects::LateEffects {
            alert_invokes: vec![quantick_control_handlers::alerts::invoke(delete)],
            ..Default::default()
        },
    );
    let refused = app.surfaces.alerts.model_state.error();
    assert!(refused.is_some(), "the refusal reaches the editor");
}
