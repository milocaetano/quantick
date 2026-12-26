//! Admitted control calls and UI commands converge at the headless owner.
use super::*;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};

#[test]
fn subfloor_admitted_bar_requests_are_idempotent_and_do_not_rebuild_again() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().focus = PaneSide::Flow;
    let target = PaneSide::Time(0);
    assert!(app.active_tab().pane_at(1).is_some());
    // Target the nonfocused pane: the focused editor's legacy passive range
    // clamp is a separate UI edit, not part of this admitted operation.
    let directory = gateway_test_directory("bar-registry-subfloor");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &cockpit_test_options())
            .unwrap()
            .select(None)
            .unwrap();
    for id in ["volume", "dollar"] {
        assert_eq!(app.active_tab().focused_side(), PaneSide::Flow);
        let text = format!("{id}:0.000000001");
        let effective = BUILTIN_BARS.parse(&text).unwrap().clamped();
        let response = remote_bar_call(
            &mut app,
            &ctx,
            &mut client,
            serde_json::json!({"pane":"1", "spec":text}),
        );
        assert_eq!(success_result(&response)["changed"], true);
        assert_eq!(
            app.active_tab().pane(target).series.state.spec(),
            &effective
        );
        assert_eq!(app.active_tab().pane(target).spec.spec(), effective);
        let revision = app.active_tab().pane(target).series.state.series_revision();
        for _ in 0..3 {
            run_frame(&mut app, &ctx);
        }
        assert_eq!(
            app.active_tab().pane(target).series.state.series_revision(),
            revision
        );
        let response = remote_bar_call(
            &mut app,
            &ctx,
            &mut client,
            serde_json::json!({"pane":"1", "spec":text}),
        );
        assert_eq!(success_result(&response)["changed"], false);
        assert_eq!(
            app.active_tab().pane(target).series.state.series_revision(),
            revision
        );
        assert_eq!(app.active_tab().pane(target).spec.pending(), None);
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn bar_registry_commands_match_admitted_remote_changes_and_refuse_missing_inputs() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("bar-registry-commands");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &cockpit_test_options())
            .unwrap()
            .select(None)
            .unwrap();

    for text in [
        "tick:3",
        "volume:5",
        "dollar:500",
        "time:1s",
        "imbalance:8",
        "imbalance:volume:8",
        "imbalance:dollar:8",
    ] {
        let config = BUILTIN_BARS.parse(text).unwrap();
        app.active_tab_mut()
            .flow_pane
            .spec
            .update(
                SelectionCommand::Replace(config),
                BarInputAvailability::PRINTS,
            )
            .unwrap();
        app.active_tab_mut().apply_spec_changes();
        app.active_tab_mut().apply_spec_changes();
        let expected =
            quantick_engine::fixture::write_bars(app.active_tab().flow_pane.series.state.bars());
        app.active_tab_mut().flow_pane.set_spec(TICK.of(50));
        let response = remote_bar_call(
            &mut app,
            &ctx,
            &mut client,
            serde_json::json!({"pane":"0", "spec":text}),
        );
        assert!(
            matches!(
                response.outcome,
                quantick_control::envelope::ResponseOutcome::Success { .. }
            ),
            "{text}: {:?}",
            response.outcome
        );
        assert_eq!(app.active_tab().flow_pane.series.state.spec(), &config);
        assert_eq!(
            quantick_engine::fixture::write_bars(app.active_tab().flow_pane.series.state.bars()),
            expected
        );
    }
    let before = *app.active_tab().flow_pane.series.state.spec();
    for text in [
        "trades:10",
        "tick:0",
        "unknown:10",
        "time:99ms",
        "imbalance:unknown:8",
    ] {
        let response = remote_bar_call(
            &mut app,
            &ctx,
            &mut client,
            serde_json::json!({"pane":"0", "spec":text}),
        );
        assert_eq!(
            response_error(&response).code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST
        );
        assert_eq!(
            app.active_tab().flow_pane.series.state.spec(),
            &before,
            "a refused command is atomic"
        );
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).unwrap();
}

/// A pane header reads the selection `layout.pane.set_bar_spec` writes, on the
/// pane the call named.
#[test]
fn a_remote_bar_change_shows_on_that_panes_header() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("bar-registry-header");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &cockpit_test_options())
            .unwrap()
            .select(None)
            .unwrap();
    let response = remote_bar_call(
        &mut app,
        &ctx,
        &mut client,
        serde_json::json!({"pane":"0", "spec":"tick:777"}),
    );
    assert!(matches!(
        response.outcome,
        quantick_control::envelope::ResponseOutcome::Success { .. }
    ));
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        texts.iter().any(|text| text.starts_with("Tick · 777")),
        "{texts:?}"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn bar_registry_remote_changes_still_require_the_granted_layout_scope() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("bar-registry-denied");
    grant_annotate_for_test(&mut app, "all-reads");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &cockpit_test_options())
            .unwrap()
            .select(None)
            .unwrap();
    let before = *app.active_tab().flow_pane.series.state.spec();
    let response = remote_bar_call(
        &mut app,
        &ctx,
        &mut client,
        serde_json::json!({"pane":"0", "spec":"tick:3"}),
    );
    assert_eq!(
        response_error(&response).code.as_str(),
        quantick_control::error::codes::PERMISSION_DENIED
    );
    assert_eq!(app.active_tab().flow_pane.series.state.spec(), &before);
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).unwrap();
}

// V1 intentionally retains its historical float result and is refused by the
// wire codec. The registry change uses the admitted, encodable v2 contract.
fn remote_bar_call(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    client: &mut quantick_control_local::client::LocalClient,
    payload: serde_json::Value,
) -> quantick_control::envelope::ResponseEnvelope {
    let request_id = client
        .send_versioned_with_key("layout.pane.set_bar_spec", 2, payload, None)
        .unwrap();
    wait_for_bar_response(app, ctx, client, &request_id);
    let response = client.read().unwrap();
    assert_eq!(response.request_id, request_id);
    response
}

// A UI operation is complete before its worker necessarily serializes the reply.
// An extra frame here would be a new passive editor operation, not part of the call.
fn wait_for_bar_response(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    client: &mut quantick_control_local::client::LocalClient,
    request_id: &quantick_control::id::RequestId,
) {
    app.control
        .control_access
        .as_mut()
        .unwrap()
        .arm_completion_for_test(request_id.clone());
    for _ in 0..400 {
        run_frame(app, ctx);
        if app
            .control
            .control_access
            .as_ref()
            .unwrap()
            .completed_for_test(request_id)
            || client.reply_pending(std::time::Duration::from_millis(5))
        {
            break;
        }
    }
}

/// Owns the only response gate; unwinding releases the worker as well.
struct BarResponseGate {
    target: std::sync::Arc<std::sync::Mutex<Option<quantick_control::id::RequestId>>>,
    reached: crossbeam_channel::Receiver<quantick_control::id::RequestId>,
    release: crossbeam_channel::Sender<()>,
}

impl BarResponseGate {
    fn install(app: &mut QuantickApp, ctx: &egui::Context, directory: &std::path::Path) -> Self {
        let target = std::sync::Arc::new(std::sync::Mutex::new(None));
        let observed_target = std::sync::Arc::clone(&target);
        let (reached_tx, reached) = crossbeam_channel::bounded(1);
        let (release, release_rx) = crossbeam_channel::bounded(1);
        let before_write =
            std::sync::Arc::new(move |request_id: &quantick_control::id::RequestId| {
                if observed_target.lock().unwrap().as_ref() != Some(request_id) {
                    return;
                }
                reached_tx.try_send(request_id.clone()).unwrap();
                release_rx
                    .recv_timeout(Self::window())
                    .expect("the test releases its response gate");
            });
        app.control
            .control_access
            .as_mut()
            .unwrap()
            .enable_before_write_for_test(
                crate::control::repaint(ctx),
                directory.to_path_buf(),
                before_write,
            );
        wait_for_test_gateway_descriptor(app, ctx);
        Self {
            target,
            reached,
            release,
        }
    }

    fn window() -> std::time::Duration {
        std::time::Duration::from_millis(quantick_control::limits::CONTROL_REQUEST_TIMEOUT_MS)
    }

    fn arm(&self, app: &mut QuantickApp, request_id: &quantick_control::id::RequestId) {
        *self.target.lock().unwrap() = Some(request_id.clone());
        app.control
            .control_access
            .as_mut()
            .unwrap()
            .arm_completion_for_test(request_id.clone());
    }

    fn wait_until_held(&self, request_id: &quantick_control::id::RequestId) {
        assert_eq!(
            &self.reached.recv_timeout(Self::window()).unwrap(),
            request_id
        );
    }
}

impl Drop for BarResponseGate {
    fn drop(&mut self) {
        let _ = self.release.try_send(());
    }
}

/// The flow pane's entry in the chart read, checked against the scope's
/// published schema.
fn flow_pane_read(app: &QuantickApp) -> serde_json::Value {
    let scope = observer_scope("chart.summary");
    let mut registry = crate::control::standard_registry().unwrap();
    let schema = registry
        .descriptors()
        .find(|descriptor| descriptor.scope_id == scope)
        .map(|descriptor| descriptor.schema.clone())
        .unwrap();
    let capture = registry
        .capture(app, &observer_instance(), std::slice::from_ref(&scope))
        .unwrap()
        .into_serialized()
        .unwrap();
    let value = &capture.scopes[&scope].value;
    quantick_control::schema::validate_instance(&schema, value).unwrap();
    let flow = app.active_tab().flow_pane.id.to_string();
    value["panes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pane| pane["pane_id"] == flow)
        .unwrap()
        .clone()
}

/// A Renko pane reads its price step off its own prints, and the chart read
/// says so as data: how many prints the rule holds uncut while they have not
/// shown it, then the step — named inferred — the prints off it, and the
/// prints stamped out of order.
#[test]
fn the_chart_read_names_a_renko_panes_inferred_step_and_its_uncut_prints() {
    let (mut app, _feed, _commands, _book) = test_app();
    let renko = BUILTIN_BARS.parse("renko:3").unwrap();
    assert!(app.active_tab_mut().set_pane_bar_spec(0, renko).unwrap());
    // Two-point moves: sixty-four distances freeze a two-point step, and a
    // print a point off it is cut on that step and counted.
    let mut prices: Vec<i64> = (0..65).map(|i| 100 + 2 * (i % 2)).collect();
    prices.push(105);
    let tape: Vec<_> = prices
        .iter()
        .zip(1_u64..)
        .map(|(price, id)| quantick_engine::Trade {
            price: Decimal::from(*price),
            ..trade(id)
        })
        .collect();
    for print in &tape[..10] {
        app.active_tab_mut().flow_pane.ingest_live_trade(print);
    }
    let holding = flow_pane_read(&app);
    assert_eq!(holding["held_prints"], "10");
    assert_eq!(holding["off_grid_prints"], "0");
    assert!(holding.get("inferred_price_step").is_none(), "{holding}");

    for print in &tape[10..] {
        app.active_tab_mut().flow_pane.ingest_live_trade(print);
    }
    let read = flow_pane_read(&app);
    assert_eq!(read["inferred_price_step"], "2", "{read}");
    assert_eq!(read["held_prints"], "0");
    assert_eq!(read["off_grid_prints"], "1");
    assert_eq!(read["late_prints"], "0");

    // A print stamped before the latest one is labelled, not reordered.
    let early = quantick_engine::Trade {
        timestamp_ms: 1_000,
        price: Decimal::from(104),
        ..trade(100)
    };
    app.active_tab_mut().flow_pane.ingest_live_trade(&early);
    assert_eq!(flow_pane_read(&app)["late_prints"], "1");
}

#[test]
fn delayed_bar_response_preserves_focused_operation_value() {
    delayed_bar_response_fixture(false);
    delayed_bar_response_fixture(true);
}

fn delayed_bar_response_fixture(unwind: bool) {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    run_frame(&mut app, &ctx);
    // The open bars menu draws the editor whose range clamps the value below.
    let menu = crate::pane_header::menu_id(app.active_tab().flow_pane.id);
    egui::Popup::open_id(&ctx, menu);
    let directory = gateway_test_directory("bar-registry-delayed-response");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    let gate = BarResponseGate::install(&mut app, &ctx, &directory);
    let mut client =
        quantick_control_local::client::discover_in(&directory, &cockpit_test_options())
            .unwrap()
            .select(None)
            .unwrap();
    let config = BUILTIN_BARS.parse("dollar:500").unwrap();
    let request_id = client
        .send_versioned_with_key(
            "layout.pane.set_bar_spec",
            2,
            serde_json::json!({"pane":"0", "spec":"dollar:500"}),
            None,
        )
        .unwrap();
    gate.arm(&mut app, &request_id);
    wait_for_bar_response(&mut app, &ctx, &mut client, &request_id);
    assert!(
        app.control
            .control_access
            .as_ref()
            .unwrap()
            .completed_for_test(&request_id)
    );
    gate.wait_until_held(&request_id);
    // The header draws before the gateway runs, so its editor sees the value the
    // frame after the call landed.
    run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().flow_pane.series.state.spec(), &config);
    assert_eq!(
        app.active_tab().flow_pane.spec.pending(),
        Some(BUILTIN_BARS.parse("dollar:1000").unwrap())
    );
    assert!(!client.reply_pending(std::time::Duration::from_millis(5)));
    if unwind {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _owned_gate = gate;
            panic!("exercise response-gate cleanup during assertion unwinding");
        }));
        assert!(result.is_err());
    } else {
        drop(gate);
    }
    let response = client.read().unwrap();
    assert_eq!(response.request_id, request_id);
    assert!(matches!(
        response.outcome,
        quantick_control::envelope::ResponseOutcome::Success { .. }
    ));
    assert_eq!(app.active_tab().flow_pane.series.state.spec(), &config);
    assert!(
        !app.control
            .control_access
            .as_ref()
            .unwrap()
            .completed_for_test(
                &quantick_control::id::RequestId::new("unrelated-request").unwrap()
            )
    );
    // A deliberate later idle frame still obeys the unchanged editor contract.
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().flow_pane.series.state.spec(),
        &BUILTIN_BARS.parse("dollar:1000").unwrap()
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).unwrap();
}

/// Show as trades toasts the selector's reason while the feed has no counter,
/// and recuts the pane once a reading is in.
#[test]
fn show_as_trades_by_hand_toasts_a_refusal_and_recuts_with_agent_access_off() {
    use quantick_engine::bar_selection::{BarUnavailable, SelectionError};
    let (mut app, _feed, _commands, _book) = test_app();
    assert_agent_access_off(&app);
    app.apply_toolbar_action(ToolbarAction::ShowAsTrades);
    let refusal = SelectionError::Unavailable(BarUnavailable::DealCounter).to_string();
    let toast = app.surfaces.toast.model_state.message();
    assert_eq!(toast, Some(refusal.as_str()));
    let tab = app.active_tab_mut();
    tab.link.feed_capabilities.deal_counter = true;
    tab.observe_deal_counter(quantick_engine::DealSample {
        time_ms: 1_000,
        session_deals: 100,
    });
    app.apply_toolbar_action(ToolbarAction::ShowAsTrades);
    let bars = app.active_tab().flow_pane.series.state.spec().definition();
    assert!(bars.needs_deal_counter());
}

/// The quick bar switch's choice runs as the trader's hand: the pane it
/// opened over recuts, and a refusal reaches the toast.
#[test]
fn the_bar_switch_hand_call_recuts_its_pane_and_toasts_a_refusal() {
    let (mut app, _commands) = app_with_history(20);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    // The context pane is built by the frames after the layout change.
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let request = quantick_ui_model::bar_switch::BarSwitchRequest {
        tab: app.runtime.tabs.active_id(),
        side: PaneSide::Time(0),
        config: BUILTIN_BARS.parse("time:5m").unwrap(),
    };
    let gone = quantick_ui_model::bar_switch::BarSwitchRequest {
        tab: u64::MAX,
        ..request
    };
    frame_calls::apply_late_effects(
        &mut app,
        quantick_ui_model::late_effects::LateEffects {
            hand: vec![request.call(), gone.call()],
            ..Default::default()
        },
    );
    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).series.state.spec(),
        &request.config
    );
    assert!(app.surfaces.toast.model_state.message().is_some());
}
