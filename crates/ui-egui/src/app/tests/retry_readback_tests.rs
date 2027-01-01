//! The retry matrix's rows, proven through the real local gateway.
//!
//! The retry matrix makes one claim per row:
//! retry it under the same key and get the first answer without a
//! second effect, or read it back and learn whether it applied. Every test
//! here makes a real connection to a real gateway — the socket, the handshake,
//! `ObserverContract::prepare`, the idempotency store, `execute_on_ui` — and
//! reconciles through the read the matrix names for that capability, looked
//! up from `control::retry_matrix` rather than restated, so a row that names
//! the wrong read fails here as well as in the drift guard.
//!
//! Two tests stay here because the composed window is their subject: every
//! reachable `optional` row retried under its key through the real app host,
//! and a keyed action held past its deadline. A row's own rule is proven by
//! the crate that decides it, and the matrix's proof column names that test:
//! the key policy in `control`, the grants and refusals in `control-host`,
//! the answer the wire refuses in `gateway`, each handler's effect in
//! `control-handlers`, the feed state in `session`. Rules every row shares
//! are their owners' own tests, not cited per row: the idempotency store in
//! `control-host` and revocation in `gateway`.
//!
//! The application thread is served through the gateway's `retry_seams`
//! where a test has to see what reached it: [`ServedRequest::began`] is the
//! flag the idempotency store's unknown-outcome branch reads, so "the retry
//! did not act" is asserted on exactly the thing that decides it.

use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use quantick_control::{
    envelope::{ResponseEnvelope, ResponseOutcome},
    error::codes,
    id::{ConnectionId, IdempotencyKey, RequestId},
    limits::CONTROL_DEFAULT_PAGE_ITEMS,
};
use quantick_control_local::client::{ConnectOptions, LocalClient};
use quantick_control_wire::readback::{Expect, Replay, SampleFacts};
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlAccess, retry_matrix};
use quantick_shell_runtime::control_hosting::{docs, gateway::retry_seams::ServedRequest};

/// The name every test client connects under, and so the author every object
/// an interrupted call placed is attributed to.
#[path = "home_tab_control_tests.rs"]
mod home_tab_control;
#[path = "market_window_control_tests.rs"]
mod market_window_control;
#[path = "native_window_control_tests.rs"]
mod native_window_control;
#[path = "replay_day_strip_tests.rs"]
mod replay_day_strip;
#[path = "settings_desk_control_tests.rs"]
mod settings_desk_control;

const CLIENT_NAME: &str = "quantick integration test";

#[path = "appearance_control_tests.rs"]
mod appearance_control;
#[path = "asset_bubbles_save_tests.rs"]
mod asset_bubbles_save_tests;
#[path = "candle_aggression_tests.rs"]
mod candle_aggression;
#[path = "chart_settings_control_tests.rs"]
mod chart_settings_control;
#[path = "drawing_magnet_control_tests.rs"]
mod drawing_magnet_control;
#[path = "drawing_text_control_tests.rs"]
mod drawing_text_control;
#[path = "layer_control_tests.rs"]
mod layer_control;
#[path = "native_indicator_operator_tests.rs"]
mod native_indicator_operator;
#[path = "native_tape_readback_tests.rs"]
mod native_tape_readback_tests;
#[path = "pane_header_tests.rs"]
mod pane_header_tests;
#[path = "price_axis_control_tests.rs"]
mod price_axis_control;
#[path = "script_editor_control.rs"]
mod script_editor_control;
#[path = "tape_navigation_tests.rs"]
mod tape_navigation;
#[path = "mutation_uncertainty_tests.rs"]
mod uncertainty;

/// Scopes a client asks for: the safe reads plus `extra`.
fn options(profile: &str, extra: &[&str]) -> ConnectOptions {
    let mut scopes = gateway_test_scopes();
    for id in extra {
        scopes.insert(quantick_control::id::PermissionId::new(*id).unwrap());
    }
    ConnectOptions::for_profile(profile, CLIENT_NAME, env!("CARGO_PKG_VERSION"), scopes)
}

fn connect(directory: &std::path::Path, options: &ConnectOptions) -> LocalClient {
    quantick_control_local::client::discover_in(directory, options)
        .unwrap()
        .select(None)
        .unwrap()
}

/// The layout tier most of these tests drive the window with.
const COCKPIT_SCOPES: &[&str] = &["cockpit", "cockpit.layout"];

/// Grant the layout tier and open a gateway in a directory of its own.
fn open_cockpit_gateway(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    name: &str,
) -> std::path::PathBuf {
    let directory = gateway_test_directory(name);
    grant_annotate_for_test(app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(app, ctx, &directory, 4);
    directory
}

/// [`open_cockpit_gateway`] under kittest.
fn cockpit_gateway_on(h: &mut AppHarness, name: &str) -> std::path::PathBuf {
    grant_annotate_for_test(h.state_mut(), "all-reads,cockpit,cockpit.layout");
    gateway_on(h, name)
}

/// A client on the layout tier.
fn cockpit_client(directory: &std::path::Path) -> LocalClient {
    connect(directory, &options("cockpit", COCKPIT_SCOPES))
}

/// Lend the control host to `act` with the application beside it, the way a
/// frame does.
fn with_access<R>(
    app: &mut QuantickApp,
    act: impl FnOnce(&mut ControlAccess, &mut QuantickApp) -> R,
) -> R {
    let mut access = app
        .control
        .control_access
        .take()
        .expect("control access is installed");
    let result = act(&mut access, app);
    app.control.control_access = Some(access);
    result
}

fn serve(app: &mut QuantickApp) -> Vec<ServedRequest> {
    with_access(app, |access, app| access.serve_queued_for_test(app))
}

/// One keyed call at version 1, the application thread served through the
/// seam; the answer and every request the application took off its queue
/// meanwhile.
fn keyed_call(
    app: &mut QuantickApp,
    client: &mut LocalClient,
    request_id: &str,
    capability: &str,
    payload: Value,
    key: &str,
) -> (ResponseEnvelope, Vec<ServedRequest>) {
    keyed_call_at(app, client, request_id, capability, 1, payload, key)
}

/// [`keyed_call`] at a named capability version.
fn keyed_call_at(
    app: &mut QuantickApp,
    client: &mut LocalClient,
    request_id: &str,
    capability: &str,
    version: u32,
    payload: Value,
    key: &str,
) -> (ResponseEnvelope, Vec<ServedRequest>) {
    let sent = client
        .send_with_request_id(
            RequestId::new(request_id).unwrap(),
            capability,
            version,
            payload,
            Some(IdempotencyKey::new(key.to_owned()).unwrap()),
        )
        .expect("the request is sent");
    let mut served = Vec::new();
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        served.extend(serve(app));
        if client.reply_pending(Duration::from_millis(5)) {
            break;
        }
        assert!(Instant::now() < deadline, "no answer to {request_id}");
    }
    let response = client.read().expect("the gateway answered");
    assert_eq!(response.request_id, sent);
    (response, served)
}

/// [`keyed_call`] without a key.
fn unkeyed_call(
    app: &mut QuantickApp,
    client: &mut LocalClient,
    capability: &str,
    payload: Value,
) -> (ResponseEnvelope, Vec<ServedRequest>) {
    unkeyed_call_at(app, client, capability, 1, payload)
}

/// [`unkeyed_call`] at a named capability version.
fn unkeyed_call_at(
    app: &mut QuantickApp,
    client: &mut LocalClient,
    capability: &str,
    version: u32,
    payload: Value,
) -> (ResponseEnvelope, Vec<ServedRequest>) {
    let sent = client
        .send_versioned_with_key(capability, version, payload, None)
        .expect("the request is sent");
    let mut served = Vec::new();
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        served.extend(serve(app));
        if client.reply_pending(Duration::from_millis(5)) {
            break;
        }
        assert!(Instant::now() < deadline, "no answer to {capability}");
    }
    let response = client.read().expect("the gateway answered");
    assert_eq!(response.request_id, sent);
    (response, served)
}

fn error_code(response: &ResponseEnvelope) -> Option<&str> {
    match &response.outcome {
        ResponseOutcome::Success { .. } => None,
        ResponseOutcome::Failure { error } => Some(error.code.as_str()),
    }
}

/// Every value at a matrix field's paths: `, ` between paths, dotted
/// properties, `[]` stepping into an array. The same grammar
/// `retry_matrix::schema_has_path` checks against the published schema, walked
/// here over a real answer.
fn values_at(value: &Value, row: &quantick_control_wire::readback::Readback) -> Vec<Value> {
    row.paths()
        .flat_map(|path| values_at_path(value, path))
        .collect()
}

fn values_at_path(value: &Value, path: &str) -> Vec<Value> {
    let mut nodes = vec![value.clone()];
    for segment in path.split('.') {
        let (name, into_array) = match segment.strip_suffix("[]") {
            Some(name) => (name, true),
            None => (segment, false),
        };
        nodes = nodes
            .iter()
            .filter_map(|node| node.get(name))
            .flat_map(|field| {
                if into_array {
                    field.as_array().cloned().unwrap_or_default()
                } else {
                    vec![field.clone()]
                }
            })
            .collect();
    }
    nodes
}

/// The readback the matrix names for `capability`, read over `client`: the
/// values at the row's field, in the row's scope or across every retained
/// event of the row's kind.
fn readback(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    client: &mut LocalClient,
    capability: &str,
) -> Vec<Value> {
    let row = docs::retry_readback(capability).expect("the matrix has a row");
    if let Some(scope) = row.scope {
        let response = read_call(app, ctx, client, row.read, json!({ "scopes": [scope] }));
        let result = success_result(&response);
        return values_at(&result["scopes"][scope]["value"], row);
    }
    let kind = row.event.expect("a row reads a scope or an event kind");
    let mut values = Vec::new();
    let mut page = json!({ "start": "oldest", "limit": CONTROL_DEFAULT_PAGE_ITEMS });
    loop {
        let response = read_call(app, ctx, client, row.read, page);
        let result = success_result(&response);
        for event in result["events"].as_array().expect("a page of events") {
            if event["kind"] == kind {
                values.extend(values_at(event, row));
            }
        }
        if result["has_more"] != true {
            return values;
        }
        page = json!({ "cursor": result["next_cursor"], "limit": CONTROL_DEFAULT_PAGE_ITEMS });
    }
}

/// One read for a readback: a frame first, so whatever the last call set in
/// motion has had one, as the frames `remote_call` ran gave it; then the read
/// served through the seam the moment it is queued.
///
/// Not through the frames themselves: a frame's drain admits requests only
/// inside `CONTROL_UI_BUDGET_US`, and on a loaded machine the frame can spend
/// that before the drain starts (the #364 class). The read then waits frame
/// after frame and expires unserved under this module's request windows, and
/// `success_result` fails on a `control.timeout` the readback never asked
/// about (#428, #432).
fn read_call(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    client: &mut LocalClient,
    capability: &str,
    payload: Value,
) -> ResponseEnvelope {
    run_frame(app, ctx);
    unkeyed_call(app, client, capability, payload).0
}

fn connection_ids(app: &QuantickApp) -> BTreeSet<ConnectionId> {
    app.control
        .control_access
        .as_ref()
        .expect("control access is installed")
        .connection_ids_for_test()
        .into_iter()
        .collect()
}

/// Connect, and learn the id the application knows the connection by.
fn connect_listed(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    directory: &std::path::Path,
    options: &ConnectOptions,
) -> (LocalClient, ConnectionId) {
    let before = connection_ids(app);
    let client = connect(directory, options);
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        run_frame(app, ctx);
        if let Some(id) = connection_ids(app).difference(&before).next() {
            return (client, id.clone());
        }
        assert!(Instant::now() < deadline, "the connection was never listed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Two anchors on the newest bars, for the tools that need two.
fn two_anchors(app: &QuantickApp) -> Vec<Value> {
    let pane = app.active_tab().drawing_pane();
    let newest = pane.slots().saturating_sub(1);
    [newest.saturating_sub(1), newest]
        .into_iter()
        .map(|slot| {
            let time = pane.slot_open_time(slot).expect("the bar has a time");
            let price = pane
                .closed_bar(slot)
                .and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close))
                .unwrap_or(1.0);
            json!({ "time_unix_ms": time, "price": format!("{price}") })
        })
        .collect()
}

fn chart_anchors(anchors: &[Value]) -> Vec<Value> {
    anchors
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, mut anchor)| {
            anchor["bar_position"] = json!(format!("{index}.5"));
            anchor
        })
        .collect()
}

/// Builds a row's payload when the row runs, from what the rows before it made.
type Payload = fn(&mut QuantickApp, &egui::Context) -> Value;

/// Where a replayed call's payload comes from.
enum Input {
    /// The row's own sample, its placeholders filled by [`sample_facts`].
    Sample(&'static str),
    /// A `STATEFUL` entry, built when its turn comes.
    Live(Payload),
}

/// The facts a row's sample names, read off the active tab.
fn sample_facts(app: &QuantickApp) -> SampleFacts {
    let anchors = two_anchors(app);
    let chart = chart_anchors(&anchors);
    let mut corner = chart[1].clone();
    corner["price"] = chart[0]["price"].clone();
    SampleFacts {
        tab_id: json!(app.runtime.tabs.active_id().to_string()),
        pane_id: json!(app.active_tab().flow_pane.id.to_string()),
        anchor: anchors[1].clone(),
        anchors: Value::Array(anchors),
        chart_corners: json!([chart[0], chart[1], corner]),
        level_anchors: json!([chart[0], corner]),
        chart_anchors: Value::Array(chart),
        feed_id: json!(app.active_tab().core.feed_id),
    }
}

/// Every reachable `optional` row whose row is marked
/// `.replays_stateful()`, in an order where each call really acts: its
/// payload needs live window state or a call before it, so it cannot be a
/// sample on its row. Each entry says which. They run after the sampled rows,
/// in this order: the preset first gives the tab two context charts for the
/// pane calls to work on. Inputs are valid because the contract validates a
/// payload before it looks at the key, and a call refused on its input never
/// reaches the store this test is about.
fn stateful_plan() -> Vec<(&'static str, u32, Expect, Payload)> {
    use Expect::{Moves, Stays};
    vec![
        // Acts on the window before the feed rows retire its feed.
        ("layout.tab.create", 1, Moves, |_, _| json!({})),
        ("feed.reload", 1, Stays, |_, _| json!({})),
        // Live: the tab's own market.
        ("feed.source.set", 1, Stays, |app, _| {
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "feed_id": app.active_tab().core.active.0,
                "symbol": app.active_tab().core.active.1,
            })
        }),
        ("tab.market.set", 1, Stays, |app, _| {
            json!({
                "tab": app.runtime.tabs.active_id().to_string(),
                "feed": app.active_tab().core.active.0,
                "symbol": app.active_tab().core.active.1,
            })
        }),
        // A tab already on the target: the retry a dropped answer sends.
        ("feed.contract.roll", 1, Stays, |app, _| {
            let symbol = app.active_tab().core.active.1.clone();
            app.config.feeds[0]
                .contract_rolls
                .insert("ROLLED-FROM".to_owned(), symbol);
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "from_symbol": "ROLLED-FROM",
            })
        }),
        // Live: a recorded session written for the report to open.
        ("session.report.open", 1, Moves, |app, _| {
            let dir = crate::scratch::thread_dir("retry-report-history");
            std::fs::create_dir_all(dir.join("RETRY")).unwrap();
            std::fs::write(
                dir.join("RETRY/report.csv"),
                quantick_sim::history::write_header(
                    "RETRY",
                    quantick_sim::history::SessionSource::Live,
                ),
            )
            .unwrap();
            app.active_tab_mut().paper.redirect_history_dir(dir);
            json!({ "action": "session", "session": "RETRY/report.csv" })
        }),
    ]
}

/// Every reachable `optional` row, not one per family: a keyed call, its
/// answer dropped, and the retry under the same key. The retry is the first
/// outcome, readdressed; the application began the call once; a call that
/// acts answers `Success` through the real gateway; and the row's named field
/// moves when the call acted and stays when it did not — the readback
/// separating applied from not applied, which is the claim the matrix makes.
#[test]
fn every_reachable_optional_row_replays_a_dropped_answer_and_begins_once() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-every-optional");
    let scopes = "observe.user_text,cockpit,cockpit.layout,cockpit.recover,cockpit.journal.delete,cockpit.desk,cockpit.indicators,cockpit.plugin_texts";
    grant_annotate_for_test(&mut app, &format!("all-reads,{scopes}"));
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let cockpit = options("cockpit", &scopes.split(',').collect::<Vec<_>>());
    let reachable: Vec<_> = docs::retry_readbacks()
        .iter()
        .filter(|row| row.policy == quantick_control::registry::IdempotencyPolicy::Optional)
        .filter(|row| retry_matrix::reachable_by_a_grant(row.capability))
        .collect();
    let stateful = stateful_plan();
    assert_eq!(
        stateful
            .iter()
            .map(|(capability, ..)| *capability)
            .collect::<BTreeSet<_>>(),
        reachable
            .iter()
            .filter(|row| row.replay == Some(Replay::Stateful))
            .map(|row| row.capability)
            .collect(),
        "the app builds every row marked stateful, and nothing else"
    );
    // Sampled rows first, on the app as the setup left it; then the
    // stateful ones, in their own order.
    let mut plan: Vec<(&str, u32, Expect, Input)> = reachable
        .iter()
        .filter_map(|row| match row.replay {
            Some(Replay::Sample {
                version,
                expect,
                input,
            }) => Some((row.capability, version, expect, Input::Sample(input))),
            _ => None,
        })
        .collect();
    plan.extend(
        stateful
            .into_iter()
            .map(|(capability, version, expect, build)| {
                (capability, version, expect, Input::Live(build))
            }),
    );
    assert_eq!(
        plan.iter()
            .map(|(capability, ..)| *capability)
            .collect::<BTreeSet<_>>(),
        reachable.iter().map(|row| row.capability).collect(),
        "the plan covers every reachable optional row, and nothing else"
    );
    let mut client = connect(&directory, &cockpit);
    for payload in [json!({}), json!({"name": " "})] {
        let (answer, dispatched) = unkeyed_call(&mut app, &mut client, "workspace.new", payload);
        assert!(
            matches!(answer.outcome, ResponseOutcome::Failure { ref error } if error.message.contains("idempotency key"))
        );
        assert!(dispatched.is_empty());
    }
    drop(client);

    for (index, (capability, version, expected, input)) in plan.into_iter().enumerate() {
        // A connection per row: each call's records, rate and reservations
        // are its own, so one row cannot mask another.
        let mut client = connect(&directory, &cockpit);
        let row = docs::retry_readback(capability).expect("the matrix has a row");
        let payload = match input {
            Input::Sample(text) => sample_facts(&app)
                .fill(text)
                .unwrap_or_else(|error| panic!("{capability}: {error}")),
            Input::Live(build) => build(&mut app, &ctx),
        };
        let before = readback(&mut app, &ctx, &mut client, capability);
        if capability.starts_with("feed.") {
            // No venue socket from a test; see the feed test above.
            app.active_tab_mut().core.feed_id = "retired-feed".to_owned();
        }
        let key = format!("replay-{index}-{capability}");
        let (lost, first) = keyed_call_at(
            &mut app,
            &mut client,
            "first",
            capability,
            version,
            payload.clone(),
            &key,
        );
        let (retry, second) = keyed_call_at(
            &mut app,
            &mut client,
            "second",
            capability,
            version,
            payload,
            &key,
        );
        assert_eq!(
            first.len(),
            1,
            "{capability}: the call reached the application"
        );
        assert!(first[0].began, "{capability}: and got past every refusal");
        assert!(
            second.is_empty(),
            "{capability}: the retry never reached it"
        );
        assert_eq!(
            retry.outcome, lost.outcome,
            "{capability}: the first answer"
        );
        assert_eq!(retry.request_id.as_str(), "second");
        // A readback may trail its call by a rebuild — `chart.summary` reports
        // the bars as built, and they follow a new interval a frame or more
        // later — so a row that should move is read until it does.
        let deadline = Instant::now() + GATEWAY_TEST_WAIT;
        let mut after = readback(&mut app, &ctx, &mut client, capability);
        while expected == Expect::Moves && after == before && Instant::now() < deadline {
            run_frame(&mut app, &ctx);
            // Paced by the rate limit, so a slow rebuild cannot spend the
            // connection's burst and turn the next readback into a refusal.
            pause_one_request_interval();
            after = readback(&mut app, &ctx, &mut client, capability);
        }
        match expected {
            Expect::Moves => {
                assert!(
                    matches!(lost.outcome, ResponseOutcome::Success { .. }),
                    "{capability} v{version} answers through the gateway: {:?}",
                    lost.outcome
                );
                assert_ne!(
                    after, before,
                    "{capability}: `{}` shows it applied",
                    row.field
                );
            }
            Expect::Stays => {
                assert_eq!(
                    after, before,
                    "{capability}: `{}` shows it did not",
                    row.field
                );
            }
        }
    }
    close_test_gateway(&mut app, &ctx, &directory);
}

// ---------------------------------------------------------------------------
// The unknown outcome
// ---------------------------------------------------------------------------

/// The branch the store records when nobody can say: the application began a
/// keyed action and had still not answered a full request window after the
/// call's deadline. The retry is refused, not retryable, and told to read the
/// state back — and the readback settles what the retry could not.
#[test]
fn a_keyed_action_held_past_its_deadline_is_refused_as_unknown_and_reconciled_by_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-unknown");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    // Long enough that the seam below always serves the call inside its
    // deadline on a loaded machine; the test waits two of these in total.
    let window = Duration::from_millis(750);
    enable_test_gateway_with_limits(&mut app, &ctx, &directory, 4, window, 4);
    let mut client = cockpit_client(&directory);
    let before = readback(&mut app, &ctx, &mut client, "layout.tab.create").len();

    client
        .send_with_request_id(
            RequestId::new("first").unwrap(),
            "layout.tab.create",
            1,
            json!({}),
            Some(IdempotencyKey::new("held-key".to_owned()).unwrap()),
        )
        .expect("the request is sent");
    wait_for_queued_gateway_requests(&app, 1);
    // The application acts and keeps its answer: from the response worker's
    // side, an application thread still inside the action.
    let held = with_access(&mut app, |access, app| {
        access.serve_one_withholding_answer_for_test(app)
    })
    .expect("the call was queued");
    assert!(
        held.served.began,
        "served inside its deadline, so it may have acted"
    );

    let first = client.read().expect("the deadline answers");
    assert_eq!(error_code(&first), Some(codes::TIMEOUT));
    assert!(
        !response_error(&first).retryable,
        "even a keyed timeout cannot promise retention before a future retry"
    );

    // Deliberately probe despite the refusal to prove the reservation keeps
    // deduplicating and settles into readback advice. A compliant caller
    // reconciles without these probes; they never execute a second action.
    let mut attempts = 0;
    let (refused, served) = loop {
        attempts += 1;
        let (response, served) = keyed_call(
            &mut app,
            &mut client,
            &format!("retry-{attempts}"),
            "layout.tab.create",
            json!({}),
            "held-key",
        );
        if error_code(&response) != Some(codes::REQUEST_IN_PROGRESS) {
            break (response, served);
        }
        assert!(attempts < 400, "the settle window never closed");
        std::thread::sleep(Duration::from_millis(50));
    };

    assert!(served.is_empty(), "no retry reached the application");
    assert_eq!(error_code(&refused), Some(codes::TIMEOUT));
    let error = response_error(&refused);
    assert!(
        !error.retryable,
        "retrying this key cannot learn the outcome"
    );
    assert!(
        error
            .context
            .next_steps
            .iter()
            .any(|step| step.contains("Read the state back")),
        "the refusal names the readback: {:?}",
        error.context.next_steps
    );
    // Reconciliation, through the read the matrix names: the call applied.
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "layout.tab.create").len(),
        before + 1,
        "the held call made its layout, and the retries made none"
    );
    // The answer arriving now has nobody to go to, and changes nothing.
    assert!(!held.deliver(), "the worker settled without it");
    let (again, served) = keyed_call(
        &mut app,
        &mut client,
        "again",
        "layout.tab.create",
        json!({}),
        "held-key",
    );
    assert!(served.is_empty());
    assert_eq!(again.outcome, refused.outcome, "the refusal is stable");
    close_test_gateway(&mut app, &ctx, &directory);
}
