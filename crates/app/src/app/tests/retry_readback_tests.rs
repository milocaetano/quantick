//! The retry matrix's rows, proven through the real local gateway.
//!
//! `docs/control-plane/retry-matrix.md` makes one claim per mutable
//! capability: retry it under the same key and get the first answer without a
//! second effect, or read it back and learn whether it applied. Every test
//! here makes a real connection to a real gateway — the socket, the handshake,
//! `ObserverContract::prepare`, the idempotency store, `execute_on_ui` — and
//! reconciles through the read the matrix names for that capability, looked
//! up from `control::retry_matrix` rather than restated, so a row that names
//! the wrong read fails here as well as in the drift guard.
//!
//! Two ways a call goes unanswered are exercised, because they are the two a
//! client meets:
//!
//! - **A dropped answer on a live connection.** The client sent a keyed call,
//!   the application acted, and the reply never reached whatever was waiting
//!   for it. The client retries under the same key on the same connection.
//! - **A lost connection.** The client's socket went away with the call in
//!   flight and no answer. Deduplication ends with the connection (#362), so
//!   this client reconciles by reading back over a new one. The tests drive
//!   both outcomes the client cannot tell apart: the call was already queued
//!   and the application ran it (*applied*), or the trader withdrew the
//!   connection's access before the application reached it and it was
//!   refused before dispatch (*not applied*). Only the readback separates
//!   them, which is the claim.
//!
//! The application thread is served through the `#[cfg(test)]` seams in
//! `control/gateway/tests/retry_seams_tests.rs` where a test has to see what reached it:
//! [`crate::control::ServedRequest::began`] is the flag the idempotency store's
//! unknown-outcome branch reads, so "the retry did not act" is asserted on
//! exactly the thing that decides it.

use quantick_layers::OrderflowSwitch;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

use quantick_control::{
    error::codes,
    id::{ConnectionId, IdempotencyKey, RequestId},
    limits::CONTROL_DEFAULT_PAGE_ITEMS,
    wire::{ResponseEnvelope, ResponseOutcome},
};
use quantick_control_handlers::wire::readback::{Expect, Replay, SampleFacts};
use quantick_control_local::client::{ConnectOptions, LocalClient};
use serde_json::{Value, json};

use super::*;
use crate::control::{ControlAccess, ServedRequest, retry_matrix};

/// The name every test client connects under, and so the author every object
/// an interrupted call placed is attributed to.
#[path = "home_tab_control_tests.rs"]
mod home_tab_control;
#[path = "market_window_control_tests.rs"]
mod market_window_control;
#[path = "native_window_control_tests.rs"]
mod native_window_control;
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

const ANNOTATE_SCOPES: &[&str] = &[
    "annotate",
    "annotate.attention",
    "annotate.chart",
    "annotate.notification",
    "annotate.script",
    "annotate.sound",
];

fn connect(directory: &std::path::Path, options: &ConnectOptions) -> LocalClient {
    quantick_control_local::client::discover_in(directory, options)
        .unwrap()
        .select(None)
        .unwrap()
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
        .send_with_idempotency_key(
            RequestId::new(request_id).unwrap(),
            capability,
            version,
            payload,
            IdempotencyKey::new(key.to_owned()).unwrap(),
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
        .send_versioned(capability, version, payload)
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
fn values_at(
    value: &Value,
    row: &quantick_control_handlers::wire::readback::Readback,
) -> Vec<Value> {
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
    let row = retry_matrix::readback(capability).expect("the matrix has a row");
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

/// How a client lost its call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lost {
    /// The connection dropped after the gateway queued the call; the
    /// application ran it with nobody left to tell.
    AfterQueueing,
    /// The trader withdrew the connection's access while the call was queued;
    /// the application refused it before dispatch.
    ByRevocation,
}

/// Send one unkeyed call on a fresh connection and lose it, then let the
/// application frames run. The client learns nothing either way.
fn lose_call(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    directory: &std::path::Path,
    options: &ConnectOptions,
    capability: &str,
    payload: Value,
    lost: Lost,
) {
    let (mut client, id) = connect_listed(app, ctx, directory, options);
    client
        .send(capability, payload)
        .expect("the request is sent");
    wait_for_queued_gateway_requests(app, 1);
    if lost == Lost::ByRevocation {
        with_access(app, |access, _| access.revoke(id));
    }
    drop(client);
    drain_gateway_requests(app, ctx);
}

fn count_of(values: &[Value], wanted: &Value) -> usize {
    values.iter().filter(|value| *value == wanted).count()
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

// ---------------------------------------------------------------------------
// Optional families: a dropped answer, retried under the same key
// ---------------------------------------------------------------------------

/// Layout: the retry is given the first call's recorded answer and the
/// application does not see it; then, over a new connection — where the key
/// no longer deduplicates — the matrix's readback says the layout exists, so
/// the client has nothing left to send.
#[test]
fn a_dropped_layout_answer_is_replayed_and_the_layout_is_made_once() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-layout");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let cockpit = options("cockpit", &["cockpit", "cockpit.layout"]);
    let mut client = connect(&directory, &cockpit);
    let before = readback(&mut app, &ctx, &mut client, "layout.tab.create").len();

    let (lost, first) = keyed_call(
        &mut app,
        &mut client,
        "first",
        "layout.tab.create",
        json!({}),
        "layout-key",
    );
    // `lost` is the answer the client never saw; nothing below reads it
    // except to compare the retry against it.
    let (retry, second) = keyed_call(
        &mut app,
        &mut client,
        "second",
        "layout.tab.create",
        json!({}),
        "layout-key",
    );

    assert_eq!(first.len(), 1, "the first call reached the application");
    assert!(first[0].began, "and got past every refusal");
    assert!(second.is_empty(), "the retry never reached the application");
    assert!(matches!(lost.outcome, ResponseOutcome::Success { .. }));
    assert_eq!(retry.outcome, lost.outcome, "the retry is the first answer");
    assert_eq!(
        retry.request_id.as_str(),
        "second",
        "addressed to the retry"
    );
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "layout.tab.create").len(),
        before + 1,
        "one layout, not two"
    );

    drop(client);
    let mut reconnected = connect(&directory, &cockpit);
    assert_eq!(
        readback(&mut app, &ctx, &mut reconnected, "layout.tab.create").len(),
        before + 1,
        "a new connection reconciles by readback: the layout is there"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// Feed recovery: the same guarantee, on a tab whose feed has left the feed
/// table — so the call really runs and answers `respawned: false` without
/// opening a venue socket from a test. What the key buys is asserted where it
/// is decided: the application began the call once.
#[test]
fn a_dropped_feed_recovery_answer_is_replayed_and_the_recovery_runs_once() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-feed");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    let before = readback(&mut app, &ctx, &mut client, "feed.reconnect");
    // Retired after the frames above, which re-sync the tab's feed id, and
    // before the calls below, which the seam serves without running one.
    app.active_tab_mut().core.feed_id = "retired-feed".to_owned();

    let (lost, first) = keyed_call(
        &mut app,
        &mut client,
        "first",
        "feed.reconnect",
        json!({}),
        "recover-key",
    );
    let (retry, second) = keyed_call(
        &mut app,
        &mut client,
        "second",
        "feed.reconnect",
        json!({}),
        "recover-key",
    );

    assert_eq!(first.len(), 1);
    assert!(first[0].began, "the recovery ran");
    assert_eq!(success_result(&lost)["respawned"], false);
    assert!(second.is_empty(), "the retry never reached the application");
    assert_eq!(retry.outcome, lost.outcome);
    assert_eq!(retry.request_id.as_str(), "second");
    let after = readback(&mut app, &ctx, &mut client, "feed.reconnect");
    assert!(!after.is_empty(), "the feed state reads back");
    assert_eq!(after, before, "nothing was respawned, and the state agrees");
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// Trade shaping declares `Optional` and no production grant reaches it, so
/// this starts the gateway under the `trader` ceiling through a test seam to
/// prove the store holds for the family before anyone hands that ceiling out.
/// [`no_production_grant_reaches_a_trade_capability_keyed_or_not`] is the
/// other half: without the seam, nothing reaches it at all.
#[test]
fn a_dropped_trade_shaping_answer_is_replayed_and_the_ticket_changes_once() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-trade");
    grant_annotate_for_test(&mut app, "all-reads,observe.paper,trade");
    app.control
        .control_access
        .as_mut()
        .expect("control access is installed")
        .enable_for_test_under_ceiling(
            &ctx,
            directory.clone(),
            Duration::from_millis(quantick_control::limits::CONTROL_REQUEST_TIMEOUT_MS),
            crate::control::TRADER_PROFILE_ID,
        );
    wait_for_test_gateway_descriptor(&mut app, &ctx);
    let mut client = connect(&directory, &options("trader", &["observe.paper", "trade"]));
    let ruler_before = readback(&mut app, &ctx, &mut client, "trade.ruler.set");
    let tickets_before = readback(&mut app, &ctx, &mut client, "trade.instrument.set_money").len();

    let (lost, first) = keyed_call(
        &mut app,
        &mut client,
        "first",
        "trade.ruler.set",
        json!({ "ticks": 7 }),
        "ruler-key",
    );
    let (retry, second) = keyed_call(
        &mut app,
        &mut client,
        "second",
        "trade.ruler.set",
        json!({ "ticks": 7 }),
        "ruler-key",
    );

    assert!(
        matches!(lost.outcome, ResponseOutcome::Success { .. }),
        "{:?}",
        lost.outcome
    );
    assert_eq!(first.len(), 1);
    assert!(first[0].began);
    assert!(second.is_empty(), "the retry never reached the application");
    assert_eq!(retry.outcome, lost.outcome);
    assert_eq!(retry.request_id.as_str(), "second");
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "trade.instrument.set_money").len(),
        tickets_before + 1,
        "one `trade.ticket.changed`: the ticket changed once"
    );
    let ruler_after = readback(&mut app, &ctx, &mut client, "trade.ruler.set");
    assert_ne!(ruler_after, ruler_before, "the ruler moved");
    assert!(
        ruler_after.contains(&json!(7)),
        "and reads back where it was set: {ruler_after:?}"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// The version the matrix's layout rows are called at: the newest, which is
/// the one that can answer with the arrangement it made.
const LAYOUT_V2: u32 = 2;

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
    SampleFacts {
        tab_id: json!(app.runtime.tabs.active_id().to_string()),
        pane_id: json!(app.active_tab().flow_pane.id.to_string()),
        anchors: Value::Array(two_anchors(app)),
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
        // First, while the tab's feed still pages: the feed rows below
        // retire it. The load starts a run; the cancel ends it.
        (
            "feed.history.load",
            1,
            Moves,
            |_, _| json!({ "reach": "hours:2" }),
        ),
        ("feed.history.cancel", 1, Moves, |_, _| json!({})),
        // Live: flips the grid from what it shows now.
        ("layers.visibility.set", 1, Moves, |app, _| {
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": app.active_tab().flow_pane.id.to_string(),
                "layer_id": "grid", "visible": !app.runtime.style.canvas.grid_enabled,
            })
        }),
        // Live: the tape preset this row applies.
        ("chart.tape_view.set", 1, Moves, |app, _| {
            // The call moves a native tape: give the flow pane one.
            let tape = app.active_tab_mut().tape_mut();
            assert!(tape.apply_preset("mini index regions", false));
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": app.active_tab().flow_pane.id.to_string(),
                "window": { "kind": "fixed", "ms": 7_000 },
            })
        }),
        // Live: the zoom this row applies.
        ("chart.time_axis.reset", 1, Moves, |app, _| {
            // A zoomed candle axis, so the reset has somewhere to go.
            let pane = &mut app.active_tab_mut().flow_pane;
            pane.model.viewport.zoom(3.0);
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": app.active_tab().flow_pane.id.to_string(),
                "axis": "candles",
            })
        }),
        // Live: the lane view this row moves away from.
        ("orderflow.tape.view.set", 1, Moves, |app, _| {
            // Away from beside, so the call has somewhere to go and the
            // fold row after it still finds the tape beside the candles.
            app.active_tab_mut()
                .tape_mut()
                .set_lane_view(quantick_orderflow::LaneView::TapeOnly);
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": app.active_tab().flow_pane.id.to_string(),
                "view": "beside",
            })
        }),
        // Live: a frame first; the two rows after need the window open.
        ("orderflow.settings.open", 1, Moves, |app, ctx| {
            run_frame(app, ctx);
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "section": "bubbles",
            })
        }),
        ("orderflow.settings.section.set", 1, Moves, |app, _| {
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "section": "l2",
                "open": false,
            })
        }),
        (
            "orderflow.settings.close",
            1,
            Moves,
            |app, _| json!({ "tab_id": app.runtime.tabs.active_id().to_string() }),
        ),
        // Live: the theme this row applies.
        ("orderflow.settings.lights.set", 1, Moves, |app, _| {
            // Only a theme that authors a lit flow pane offers the lights.
            app.runtime
                .appearance
                .apply_candidate(quantick_appearance::LIGHT, false)
                .unwrap();
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "on": true,
            })
        }),
        // Live: each bubble row needs the tape preset or BTC's bound bubbles.
        ("orderflow.bubbles.size.set", 1, Moves, |app, _| {
            let tape = app.active_tab_mut().tape_mut();
            assert!(tape.apply_preset("mini index regions", false));
            tape.switch_layer(OrderflowSwitch::Bubbles, true);
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": app.active_tab().flow_pane.id.to_string(),
                "target": "tape",
                "scale": "2",
            })
        }),
        (
            "orderflow.bubbles.preset.apply",
            1,
            Stays,
            btc_bubbles_as_worn,
        ),
        ("orderflow.bubbles.reset", 1, Moves, |app, _| {
            let ids = btc_bubbles(app);
            // Off the factory look, so the reset moves the readback.
            let tape = app.active_tab_mut().tape_mut();
            assert!(tape.apply_preset("dense tape", false));
            ids
        }),
        ("orderflow.bubbles.tick.set", 1, Stays, btc_bubbles_as_worn),
        // The layout rows below act on the panes this preset makes, each on the
        // state the one before left.
        (
            "layout.preset.apply",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "preset_id": "stack2+flow" }),
        ),
        (
            "layout.focus.set",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "pane": "2" }),
        ),
        (
            "layout.pane.set_interval",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "pane": "1", "interval_ms": 7_200_000 }),
        ),
        (
            "layout.pane.set_bar_spec",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "pane": "0", "spec": "tick:77" }),
        ),
        (
            "layout.pane.move",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "from": "1", "to": "2" }),
        ),
        ("layout.pane.collapse", LAYOUT_V2, Moves, |_, _| json!({})),
        ("layout.pane.expand", LAYOUT_V2, Moves, |_, _| json!({})),
        ("layout.flow.collapse", LAYOUT_V2, Moves, |_, _| json!({})),
        ("layout.flow.expand", LAYOUT_V2, Moves, |_, _| json!({})),
        // The close needs the open before it; each journals one
        // `widget.changed` naming the pane's new state.
        ("widget.open", 1, Moves, |_, _| json!({ "id": "depth" })),
        ("widget.close", 1, Moves, |_, _| json!({ "id": "depth" })),
        // Live: the pair's pane ids.
        ("layout.pane.resize_pair", 1, Moves, |app, _| {
            json!({
                "upper_pane_id": app.active_tab().pane_at(1).unwrap().id.to_string(),
                "lower_pane_id": app.active_tab().pane_at(2).unwrap().id.to_string(),
                "fraction": "0.4"
            })
        }),
        // Two calls on one row, which holds one sample. Seven places cannot
        // come back as they were sent, so v2 refuses them — and the
        // readback stays where it was.
        (
            "layout.pane.resize",
            LAYOUT_V2,
            Stays,
            |_, _| json!({ "fraction": "0.1234567" }),
        ),
        (
            "layout.pane.resize",
            LAYOUT_V2,
            Moves,
            |_, _| json!({ "fraction": "0.5" }),
        ),
        // The market on screen, on its own bar and workspace: focused, so
        // no tab is added.
        ("market.open", 1, Stays, |app, _| {
            json!({
                "feed": app.active_tab().core.feed_id,
                "symbol": app.active_tab().core.symbol,
                "bar": app.active_tab().flow_pane.series.state.spec().to_config_string(),
                "workspace": app.runtime.workspace.files.book().tab_row(app.runtime.tabs.active_id()).0,
            })
        }),
        // Live: a symbol added to the tab's catalog for the call to remove.
        ("catalog.remove", 1, Moves, |app, _| {
            let feed = app.active_tab().core.feed_id.clone();
            app.workspace_calls()
                .market_catalog()
                .add(&feed, "RETRYUSDT")
                .unwrap();
            json!({ "feed": feed, "symbol": "RETRYUSDT" })
        }),
        // Live: a symbol no feed lists yet, added to the tab's feed.
        (
            "catalog.add",
            1,
            Moves,
            |app, _| json!({ "feed": app.active_tab().core.feed_id, "symbol": "RETRYADDUSDT" }),
        ),
        // Shown here and left below: the leave needs the show.
        ("home.show", 1, Moves, |_, _| json!({})),
        // Live: flips the perf readings from what they read now.
        (
            "settings.set",
            1,
            Moves,
            |app, _| json!({ "perf_readings": !app.health.show_perf }),
        ),
        // Live: a dialog held up, see `desk_dialog_up`.
        ("desk.export", 1, Stays, desk_dialog_up),
        ("desk.import", 1, Stays, desk_dialog_up),
        ("home.leave", 1, Moves, |_, _| json!({})),
        // Create, rename, switch: each acts on the tab the one before made.
        ("layout.tab.create", 1, Moves, |_, _| json!({})),
        (
            "layout.tab.rename",
            1,
            Moves,
            |_, _| json!({ "new_name": "Renamed on retry" }),
        ),
        // The layout that was active before the create: the first listed.
        ("layout.tab.switch", 1, Moves, |app, _| {
            let book = app.runtime.layout_state().layouts();
            json!({ "name": book.layouts()[0].name })
        }),
        // After `feed.history.*`: the test retires the tab's feed for these.
        // A tab whose feed has left the feed table: the call runs, answers
        // `respawned: false`, and the generation says so by not moving.
        ("feed.reconnect", 1, Stays, |_, _| json!({})),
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
        // A tab whose feed declares no deal counter and has no recorded day:
        // stopping a recorder that is not running acts on nothing, and the
        // scope lists no recorder either side of the call.
        (
            "feed.deal_recording.set",
            1,
            Stays,
            |_, _| json!({ "enabled": false }),
        ),
        // Live: the flow pane's first indicator.
        ("indicator.mouse_vertical_line.set", 1, Moves, |app, _| {
            let tab_id = app.runtime.tabs.active_id();
            let tab = app.active_tab();
            let view = &tab.flow_pane.indicators.all()[0];
            json!({
                "tab_id": tab_id.to_string(),
                "pane_id": tab.flow_pane.id.to_string(),
                "slot_id": view.slot.0.to_string(),
                "enabled": true,
            })
        }),
        // Live: hides the flow pane's first indicator, the trader's own.
        ("indicator.slot.set", 1, Moves, |app, _| {
            let tab = app.active_tab();
            json!({
                "target": {
                    "tab_id": app.runtime.tabs.active_id().to_string(),
                    "pane_id": tab.flow_pane.id.to_string(),
                },
                "slot_id": tab.flow_pane.indicators.all()[0].slot.0.to_string(),
                "op": { "action": "set_hidden", "hidden": true },
            })
        }),
        // A line placed for the call to act on.
        ("annotate.drawing_magnet.set", 1, Moves, |app, ctx| {
            // The settings window an earlier row opened would eat the click.
            app.surfaces.chart_settings.model_state.close();
            run_frame(app, ctx);
            let at = app
                .active_tab()
                .drawing_pane()
                .frame
                .chart_area
                .expect("the pane reported its rect")
                .center();
            let index = place_drawing(app, ctx, "horizontal-line", &[at]);
            let pane = app.active_tab().drawing_pane();
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": pane.id.to_string(),
                "drawing_id": pane.drawings.items()[index].id.0.to_string(),
                "enabled": true,
            })
        }),
        // Live: a text drawing placed for the call to edit.
        ("annotate.text.set", 1, Moves, |app, _| {
            let pane = &mut app.active_tab_mut().flow_pane;
            pane.drawings.place(
                crate::drawings::DrawingTool::by_id("text").unwrap(),
                ChartPoint::at(1.0, 100.0),
            );
            let target = drawing_text_control::target(app);
            json!({ "target": target, "text": "Retry-safe note" })
        }),
        // A long position placed for the calls to act on.
        ("annotate.position.set", 1, Moves, |app, _| {
            let mut target = placed_long_position(app);
            target["ratio"] = json!("2");
            target
        }),
        ("annotate.position.default", 1, Moves, |app, _| {
            let mut target = placed_long_position(app);
            target["action"] = json!("save");
            target
        }),
        // A dated line placed for the call to keep.
        ("annotate.drawing_scope.set", 1, Moves, |app, ctx| {
            app.surfaces.chart_settings.model_state.close();
            run_frame(app, ctx);
            place_level(app, PaneSide::Flow, 100.0);
            run_frame(app, ctx);
            let pane = &app.active_tab().flow_pane;
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": pane.id.to_string(),
                "drawing_id": pane.drawings.items().last().unwrap().id.0.to_string(),
                "scope": "all_charts",
            })
        }),
        // A line placed for the call to hide.
        ("annotate.drawing.set", 1, Moves, |app, ctx| {
            place_level(app, PaneSide::Flow, 101.0);
            run_frame(app, ctx);
            let pane = &app.active_tab().flow_pane;
            json!({
                "tab_id": app.runtime.tabs.active_id().to_string(),
                "pane_id": pane.id.to_string(),
                "drawing_id": pane.drawings.items().last().unwrap().id.0.to_string(),
                "op": { "action": "set_hidden", "hidden": true },
            })
        }),
        // A new workspace lays the tab out afresh, one chart and no flow
        // column: after every row that needs the flow pane.
        ("workspace.new", 1, Moves, |_, _| json!({ "name": "  " })),
        // Last: deleting a workspace lays its tab out as a new tab, and the rows
        // above work on the charts the earlier rows opened.
        (
            "workspace.save_as",
            1,
            Moves,
            |_, _| json!({ "name": "Retried" }),
        ),
        // The workspace rows below act on the one the save-as bound.
        ("workspace.save_to", 1, Stays, |_, _| json!({})),
        // A clean tab has nothing to revert or undo: nothing moves.
        ("workspace.revert", 1, Stays, |_, _| json!({})),
        ("workspace.revert.undo", 1, Stays, |_, _| json!({})),
        (
            "workspace.autosave.set",
            1,
            Moves,
            |_, _| json!({ "on": true }),
        ),
        // Bind, rename, colour, delete, undo: each names the workspace the one
        // before made.
        (
            "tab.workspace.set",
            1,
            Stays,
            |_, _| json!({ "name": "Retried" }),
        ),
        (
            "workspace.rename",
            1,
            Moves,
            |_, _| json!({ "name": "Retried", "to": "Renamed" }),
        ),
        (
            "workspace.colour.set",
            1,
            Moves,
            |_, _| json!({ "name": "Renamed", "colour": "ink" }),
        ),
        (
            "workspace.delete",
            1,
            Moves,
            |_, _| json!({ "name": "Renamed" }),
        ),
        // Inside its ten seconds the delete comes back; then Manage opens.
        (
            "workspace.delete.undo",
            1,
            Moves,
            |_, _| json!({ "name": "Renamed" }),
        ),
        // The canvas, in an order where each call has something to do: a
        // layout, one chart folded, maximized, restored and widened, a widget added,
        // a chart floated and docked back, the widget parked, popped out,
        // returned and removed.
        (
            "canvas.layout.pick",
            1,
            Moves,
            |_, _| json!({ "preset_id": "charts-4" }),
        ),
        ("canvas.pane.minimize", 1, Moves, first_docked_chart),
        ("canvas.pane.maximize", 1, Moves, first_docked_chart),
        ("canvas.pane.restore", 1, Moves, first_docked_chart),
        ("canvas.pane.resize", 1, Moves, |app, _| {
            // The first docked chart, wider within its row.
            let state = &app.active_tab().canvas.state;
            let slot = state.tree().panes()[0].0;
            json!({ "slot": slot, "dimension": "width", "share": "0.6" })
        }),
        ("canvas.seam.drag", 1, Moves, |app, _| {
            // The first seam that moves, dragged shut.
            let canvas = &app.active_tab().canvas;
            let at = canvas.last_canvas;
            let whole = quantick_workspace::canvas::CanvasRect::new(
                at.left(),
                at.top(),
                at.width(),
                at.height(),
            );
            let seams = quantick_workspace::canvas::tree_seams(&canvas.state, whole, 4.0);
            let seam = (seams.into_iter())
                .find(|seam| seam.resizable)
                .expect("a seam to drag");
            json!({ "path": seam.address.path, "index": seam.address.index, "travel": "-4000" })
        }),
        (
            "canvas.widget.add",
            1,
            Moves,
            |_, _| json!({ "widget_id": "timeframe-chart" }),
        ),
        // The float leaves the layout; the dock puts that chart back.
        ("canvas.pane.float", 1, Moves, first_docked_chart),
        ("canvas.pane.dock", 1, Moves, |app, _| {
            let state = &app.active_tab().canvas.state;
            json!({ "slot": state.floating().last().unwrap().slot, "edge": "left" })
        }),
        // The widget the add row opened, floating since.
        ("canvas.pane.park", 1, Moves, |app, _| {
            let slot = app.active_tab().canvas.state.floating()[0].slot;
            json!({ "slot": slot, "corner": "bottom_right" })
        }),
        ("canvas.pane.pop_out", 1, Moves, |app, _| {
            let slot = app.active_tab().canvas.state.floating()[0].slot;
            json!({ "slot": slot, "monitor": "DISPLAY2" })
        }),
        (
            "canvas.pane.return",
            1,
            Moves,
            |app, _| json!({ "slot": app.active_tab().canvas.state.floating()[0].slot }),
        ),
        ("canvas.pane.remove", 1, Moves, |app, _| {
            let slot = app.active_tab().canvas.state.floating()[0].slot;
            json!({ "slot": slot, "confirm": true })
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
        // Last of all: it closes the active tab, edits or not.
        ("tab.close", 1, Moves, |app, ctx| {
            // A second tab, so the one closed is not the window's last.
            let feed = app.active_tab().core.feed_id.clone();
            app.arrangement_adapter()
                .open_tab(feed, "CLOSEUSDT".to_owned(), None);
            run_frame(app, ctx);
            json!({ "save": false })
        }),
    ]
}

/// The look BTC already wears, on BTC's bound bubbles: the pick acts on nothing.
fn btc_bubbles_as_worn(app: &mut QuantickApp, _: &egui::Context) -> Value {
    let mut payload = btc_bubbles(app);
    payload["preset"] = json!("Crypto default");
    payload
}

/// BTC's bubbles bound to their asset store, for the bubble rows to act on;
/// answers the flow pane's ids.
fn btc_bubbles(app: &mut QuantickApp) -> Value {
    let config: crate::config::AppConfig =
        toml::from_str(quantick_stores::config::EMBEDDED_DEFAULT).unwrap();
    let presets = quantick_stores::bubble_presets::embedded();
    let (binding, settings) = quantick_stores::bubble_asset_store::AssetBinding::bind(
        quantick_stores::bubble_asset_store::AssetBubblesStore::default().shared(),
        &config,
        ("binance", "BTCUSDT"),
        &presets,
        false,
    );
    let tape = app.active_tab_mut().tape_mut();
    tape.bind_asset(binding, &settings);
    json!({
        "tab_id": app.runtime.tabs.active_id().to_string(),
        "pane_id": app.active_tab().flow_pane.id.to_string(),
    })
}

/// A dialog already up, so the desk's dialog rows answer without raising a
/// real one on whoever runs the tests. Its sender is never dropped, so the
/// pick stays pending for the rest of the test.
fn desk_dialog_up(app: &mut QuantickApp, _: &egui::Context) -> Value {
    let (sender, dialog) = quantick_platform::dialog::PendingDialog::channel();
    std::mem::forget(sender);
    app.runtime
        .workspace
        .picker_mut()
        .hold(crate::workspace_picker::WorkspacePick::Export, dialog);
    json!({})
}

/// A long position placed on the flow pane; answers its text target.
fn placed_long_position(app: &mut QuantickApp) -> Value {
    let pane = &mut app.active_tab_mut().flow_pane;
    quantick_drawings::update(
        &mut pane.drawings,
        quantick_drawings::DrawingIntent::Place(quantick_drawings::Placement {
            tool: crate::drawings::DrawingTool::by_id("long-position").unwrap(),
            points: vec![ChartPoint::at(1.0, 100.0), ChartPoint::at(3.0, 95.0)],
            band: quantick_drawings::DrawingBand::Price,
            opening: quantick_drawings::NewDrawing::explicit(
                Default::default(),
                Box::new(quantick_drawings::PositionPayload::default()),
            ),
            author: None,
            name: None,
            text: None,
        }),
    );
    drawing_text_control::target(app)
}

fn first_docked_chart(app: &mut QuantickApp, _: &egui::Context) -> Value {
    json!({ "slot": app.active_tab().canvas.state.tree().panes()[0].0 })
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
    app.apply_toolbar_action(ToolbarAction::AddNative("native.cvd"));
    settle_indicators(&mut app);
    let directory = gateway_test_directory("retry-every-optional");
    grant_annotate_for_test(
        &mut app,
        "all-reads,observe.user_text,cockpit,cockpit.layout,cockpit.recover,cockpit.journal.delete,cockpit.desk,cockpit.indicators",
    );
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let cockpit = options(
        "cockpit",
        &[
            "observe.user_text",
            "cockpit",
            "cockpit.layout",
            "cockpit.recover",
            "cockpit.journal.delete",
            "cockpit.desk",
            "cockpit.indicators",
        ],
    );
    let reachable: Vec<_> = retry_matrix::READBACKS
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
        let row = retry_matrix::readback(capability).expect("the matrix has a row");
        let payload = match input {
            Input::Sample(text) => sample_facts(&app)
                .fill(text)
                .unwrap_or_else(|error| panic!("{capability}: {error}")),
            Input::Live(build) => build(&mut app, &ctx),
        };
        let before = readback(&mut app, &ctx, &mut client, capability);
        if capability.starts_with("feed.") && !capability.starts_with("feed.history.") {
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
        // The palette is modal: left up, its scrim would take the clicks the
        // drawing rows after it place on the chart.
        app.surfaces
            .market_palette
            .update(quantick_ui_model::market_palette::Intent::Close);
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// D15's regression: version 2 answers every layout call that version 1
/// could not encode, with the share exact — the answer's `fraction` is the
/// `split_fraction` the workspace reads back, to the character — and version 1
/// is still registered and still dispatches, so a client written against it
/// meets the same contract it always had.
#[test]
fn layout_v2_answers_with_the_exact_share_and_v1_is_still_there() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("layout-v2");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );

    let (resized, _) = unkeyed_call_at(
        &mut app,
        &mut client,
        "layout.pane.resize",
        LAYOUT_V2,
        json!({ "fraction": "0.4" }),
    );
    assert_eq!(
        success_result(&resized)["fraction"],
        "0.4",
        "the share sent"
    );
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "layout.pane.resize"),
        vec![json!("0.4")],
        "is the share the workspace reads back"
    );
    // On a tab not drawn yet no floor can be checked, so any share is refused
    // there rather than stored as a width no drag can reach.
    app.active_tab_mut().forget_canvas_width_for_test();
    let (undrawn, served) = unkeyed_call_at(
        &mut app,
        &mut client,
        "layout.pane.resize",
        LAYOUT_V2,
        json!({ "fraction": "0.01" }),
    );
    assert_eq!(error_code(&undrawn), Some(codes::INVALID_REQUEST));
    assert!(
        served.len() == 1 && served[0].began,
        "the handler refused it"
    );
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "layout.pane.resize"),
        vec![json!("0.4")],
        "and the share is untouched"
    );
    // A share outside 0..1 is refused rather than clamped into a different
    // one, and the workspace keeps the share it had.
    for outside in ["1.5", "-0.2"] {
        let (refused, _) = unkeyed_call_at(
            &mut app,
            &mut client,
            "layout.pane.resize",
            LAYOUT_V2,
            json!({ "fraction": outside }),
        );
        assert_eq!(
            error_code(&refused),
            Some(codes::INVALID_REQUEST),
            "{outside} is refused"
        );
        assert_eq!(
            readback(&mut app, &ctx, &mut client, "layout.pane.resize"),
            vec![json!("0.4")],
            "and the share is untouched"
        );
    }
    for (capability, payload) in [
        ("layout.preset.apply", json!({ "preset_id": "stack2+flow" })),
        ("layout.focus.set", json!({ "pane": "1" })),
        ("layout.pane.move", json!({ "from": "1", "to": "2" })),
        ("layout.pane.collapse", json!({})),
        ("layout.pane.expand", json!({})),
        ("layout.flow.collapse", json!({})),
        ("layout.flow.expand", json!({})),
        (
            "layout.pane.set_interval",
            json!({ "pane": "1", "interval_ms": 300_000 }),
        ),
    ] {
        let (answer, served) =
            unkeyed_call_at(&mut app, &mut client, capability, LAYOUT_V2, payload);
        // A new preset's panes are built on the next frame, as the trader's
        // own click would find them.
        run_frame(&mut app, &ctx);
        assert_eq!(served.len(), 1, "{capability} v2 reached the application");
        let result = success_result(&answer);
        assert!(
            result["fraction"].is_string(),
            "{capability} v2 answers the share as a decimal string: {result}"
        );
    }

    let described = remote_call(
        &mut app,
        &ctx,
        &mut client,
        crate::control::DESCRIBE_CAPABILITY_ID,
        json!({}),
    );
    let versions: BTreeSet<u64> = success_result(&described)["capabilities"]
        .as_array()
        .expect("describe lists capabilities")
        .iter()
        .filter(|descriptor| descriptor["id"] == "layout.pane.collapse")
        .filter_map(|descriptor| descriptor["version"].as_u64())
        .collect();
    assert_eq!(versions, BTreeSet::from([1, 2]), "v1 stays beside v2");
    let (_, served) = unkeyed_call_at(&mut app, &mut client, "layout.pane.collapse", 1, json!({}));
    assert!(
        served.len() == 1 && served[0].began,
        "v1 still dispatches to the same handler"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// A version-1 layout call still acts and still cannot put its answer on the
/// wire — v1 is kept unchanged, as the contract asks of a superseded version.
/// What changed is what the refusal says: that the call may have acted, to
/// read the state back, and that a newer version exists. Under a key, the
/// retry replays that same refusal without acting again, and the named
/// readback settles what the answer could not.
#[test]
fn a_v1_layout_answer_the_wire_refuses_says_the_call_may_have_acted() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    // A collapse needs a context column beside the flow pane to put away.
    _ = crate::tab::layout::pick(
        app.active_tab_mut(),
        crate::canvas_layout::preset("time+flow").expect("registered"),
    );
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("layout-v1-refusal");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    let before = readback(&mut app, &ctx, &mut client, "layout.pane.collapse");

    let (refused, first) = keyed_call(
        &mut app,
        &mut client,
        "first",
        "layout.pane.collapse",
        json!({}),
        "v1-collapse",
    );
    let (again, second) = keyed_call(
        &mut app,
        &mut client,
        "second",
        "layout.pane.collapse",
        json!({}),
        "v1-collapse",
    );

    assert!(first.len() == 1 && first[0].began, "v1 acted");
    let error = response_error(&refused);
    assert_eq!(error.code.as_str(), codes::CAPABILITY_UNAVAILABLE);
    assert!(
        error
            .context
            .next_steps
            .iter()
            .any(|step| step.contains("read the state back")),
        "the refusal says the call may have acted: {:?}",
        error.context.next_steps
    );
    assert!(
        error
            .context
            .next_steps
            .iter()
            .any(|step| step.contains("control.describe")),
        "and points at the newer version"
    );
    assert!(second.is_empty(), "the keyed retry did not act again");
    assert_eq!(
        again.outcome, refused.outcome,
        "it replays the same refusal"
    );
    let after = readback(&mut app, &ctx, &mut client, "layout.pane.collapse");
    assert_ne!(after, before, "and the readback shows the collapse applied");
    assert_eq!(after, vec![json!(true)]);
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// D16's regression: every feed session a tab takes over advances the
/// generation `feed.status` reports by exactly one, through the same attach a
/// respawn takes — which is what lets a client that lost the answer to
/// `feed.reconnect` or `feed.reload` see whether the tab really took a new
/// session.
#[test]
fn the_feed_generation_advances_on_every_respawn_and_reads_back() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("feed-generation");
    grant_annotate_for_test(&mut app, "all-reads");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(&directory, &options("observer", &[]));
    let generation = |values: Vec<Value>| -> u64 {
        values
            .first()
            .and_then(Value::as_str)
            .and_then(|text| text.parse().ok())
            .expect("the tab reports its feed generation")
    };
    let before = generation(readback(&mut app, &ctx, &mut client, "feed.reconnect"));

    for respawn in 1..=2 {
        let (_events, events) = mpsc::channel(8);
        let (_book, book_events) = mpsc::channel(8);
        let (commands, _command_rx) = mpsc::channel(8);
        app.active_tab_mut().attach_for_test(FeedHandle {
            events,
            book_events,
            notices: feed::silent_notices(),
            capabilities: feed::fixed_capabilities(ProviderKind::Binance.capabilities()),
            latency: feed::unsplit_latency(),
            commands,
            replay: None,
        });
        assert_eq!(
            generation(readback(&mut app, &ctx, &mut client, "feed.reconnect")),
            before + respawn,
            "respawn {respawn} advanced the generation by one"
        );
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// Every reachable `forbidden` row refuses a key on the socket, before the
/// application sees the call: the descriptor says a retry would act twice,
/// and the gateway will not pretend otherwise by accepting one.
#[test]
fn every_reachable_forbidden_row_refuses_a_key_before_the_application() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(8);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-every-forbidden");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let mut client = connect(&directory, &options("annotator", ANNOTATE_SCOPES));
    let anchors = two_anchors(&app);
    let fib_anchors = chart_anchors(&anchors);
    let facts = sample_facts(&app);
    let rows: Vec<_> = retry_matrix::READBACKS
        .iter()
        .filter(|row| row.policy == quantick_control::registry::IdempotencyPolicy::Forbidden)
        .filter(|row| retry_matrix::reachable_by_a_grant(row.capability))
        .collect();
    assert!(!rows.is_empty());

    for (index, row) in rows.iter().enumerate() {
        // A row's own sample first; the drawings below need their anchors
        // shaped per tool, which no placeholder carries.
        let payload = match (row.replay, row.capability) {
            (Some(Replay::Sample { input, .. }), _) => facts
                .fill(input)
                .unwrap_or_else(|error| panic!("{}: {error}", row.capability)),
            (_, "annotate.label.create") => {
                json!({ "anchors": [anchors[1].clone()], "text": "k" })
            }
            (
                _,
                "annotate.horizontal_ray.create"
                | "annotate.vertical_line.create"
                | "annotate.arrow_mark_up.create"
                | "annotate.arrow_mark_down.create"
                | "annotate.anchored_vwap.create",
            ) => json!({ "anchors": [anchors[1].clone()] }),
            (
                _,
                "annotate.fib_retracement.create"
                | "annotate.fib_projection.create"
                | "annotate.rectangle.create"
                | "annotate.trend_line.create"
                | "annotate.horizontal_levels.create"
                | "annotate.long_position.create"
                | "annotate.short_position.create"
                | "annotate.ray.create"
                | "annotate.extended_line.create"
                | "annotate.ellipse.create"
                | "annotate.measure.create"
                | "annotate.date_range.create"
                | "annotate.price_range.create",
            ) => json!({ "anchors": fib_anchors }),
            (_, "annotate.parallel_channel.create" | "annotate.triangle.create") => {
                json!({ "anchors": [fib_anchors[0].clone(), fib_anchors[1].clone(), fib_anchors[0].clone()] })
            }
            (_, other) => panic!(
                "`{other}` is a reachable forbidden row with no input: append `.replays(..)` to its row"
            ),
        };
        // More rows than the limiter's burst: keep under its rate.
        pause_one_request_interval();
        let (response, served) = keyed_call(
            &mut app,
            &mut client,
            &format!("forbidden-{index}"),
            row.capability,
            payload,
            &format!("forbidden-key-{index}"),
        );
        assert!(
            served.is_empty(),
            "{} reached the application",
            row.capability
        );
        let error = response_error(&response);
        assert_eq!(
            error.code.as_str(),
            codes::INVALID_REQUEST,
            "{}",
            row.capability
        );
        assert!(
            error.message.contains("forbids idempotency keys"),
            "{} is refused for its key, not its input: {}",
            row.capability,
            error.message
        );
        assert!(!error.retryable, "{}", row.capability);
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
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
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    let before = readback(&mut app, &ctx, &mut client, "layout.tab.create").len();

    client
        .send_with_idempotency_key(
            RequestId::new("first").unwrap(),
            "layout.tab.create",
            1,
            json!({}),
            IdempotencyKey::new("held-key".to_owned()).unwrap(),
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
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

// ---------------------------------------------------------------------------
// Forbidden families: a lost call, resolved by readback
// ---------------------------------------------------------------------------

/// Every annotate capability: a lost create resolves by counting the caller's
/// drawings, a lost remove by looking for the id it named.
#[test]
fn an_interrupted_annotation_is_resolved_by_its_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(8);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-annotate");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let annotator = options("annotator", ANNOTATE_SCOPES);
    // Listed before any call is lost, so the revocation below can never
    // mistake the reader for the connection it withdraws.
    let (mut reader, _) = connect_listed(&mut app, &ctx, &directory, &annotator);
    let anchors = two_anchors(&app);
    let fib_anchors = chart_anchors(&anchors);
    let mut level = fib_anchors[1].clone();
    level["price"] = fib_anchors[0]["price"].clone();
    let mine = json!(CLIENT_NAME);

    for (capability, payload) in [
        (
            "annotate.label.create",
            json!({ "anchors": [anchors[1].clone()], "text": "lost label" }),
        ),
        (
            "annotate.arrow.create",
            json!({ "anchors": anchors.clone() }),
        ),
        (
            "annotate.zone.create",
            json!({ "anchors": anchors.clone() }),
        ),
        (
            "annotate.fixed_range_profile.create",
            json!({ "anchors": anchors.clone() }),
        ),
        (
            "annotate.fib_retracement.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.fib_projection.create",
            json!({ "anchors": [fib_anchors[0].clone(), fib_anchors[1].clone(), fib_anchors[1].clone()] }),
        ),
        (
            "annotate.rectangle.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.trend_line.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.parallel_channel.create",
            json!({ "anchors": [fib_anchors[0].clone(), fib_anchors[1].clone(), fib_anchors[0].clone()] }),
        ),
        (
            // Level anchors: one line, so one more authored drawing.
            "annotate.horizontal_levels.create",
            json!({ "anchors": [fib_anchors[0].clone(), level.clone()] }),
        ),
        (
            "annotate.ray.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.extended_line.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.ellipse.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.measure.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.date_range.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.price_range.create",
            json!({ "anchors": fib_anchors.clone() }),
        ),
        (
            "annotate.triangle.create",
            json!({ "anchors": [fib_anchors[0].clone(), fib_anchors[1].clone(), level.clone()] }),
        ),
        (
            "annotate.horizontal_ray.create",
            json!({ "anchors": [anchors[1].clone()] }),
        ),
        (
            "annotate.vertical_line.create",
            json!({ "anchors": [anchors[1].clone()] }),
        ),
        (
            "annotate.arrow_mark_up.create",
            json!({ "anchors": [anchors[1].clone()] }),
        ),
        (
            "annotate.arrow_mark_down.create",
            json!({ "anchors": [anchors[1].clone()] }),
        ),
        (
            "annotate.anchored_vwap.create",
            json!({ "anchors": [anchors[1].clone()] }),
        ),
    ] {
        for (lost, applied) in [(Lost::ByRevocation, false), (Lost::AfterQueueing, true)] {
            // The reader reads more often than the limiter's burst allows.
            pause_one_request_interval();
            pause_one_request_interval();
            let before = count_of(&readback(&mut app, &ctx, &mut reader, capability), &mine);
            lose_call(
                &mut app,
                &ctx,
                &directory,
                &annotator,
                capability,
                payload.clone(),
                lost,
            );
            let after = count_of(&readback(&mut app, &ctx, &mut reader, capability), &mine);
            assert_eq!(
                after,
                before + usize::from(applied),
                "{capability}, lost {lost:?}: the readback says applied = {applied}"
            );
        }
    }

    let placed = remote_call(
        &mut app,
        &ctx,
        &mut reader,
        "annotate.label.create",
        json!({ "anchors": [anchors[1].clone()], "text": "to remove" }),
    );
    let id = success_result(&placed)["annotation_id"].clone();
    for (lost, applied) in [(Lost::ByRevocation, false), (Lost::AfterQueueing, true)] {
        lose_call(
            &mut app,
            &ctx,
            &directory,
            &annotator,
            "annotate.remove",
            json!({ "annotation_id": id }),
            lost,
        );
        let listed = readback(&mut app, &ctx, &mut reader, "annotate.remove").contains(&id);
        assert_eq!(
            listed, !applied,
            "annotate.remove, lost {lost:?}: the readback says applied = {applied}"
        );
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// A mark is an append to the journal and nothing else, so the journal is its
/// readback: the note the caller sent is either there or it is not.
#[test]
fn an_interrupted_attention_mark_is_resolved_by_its_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-mark");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let annotator = options("annotator", ANNOTATE_SCOPES);
    // Listed before any call is lost, so the revocation below can never
    // mistake the reader for the connection it withdraws.
    let (mut reader, _) = connect_listed(&mut app, &ctx, &directory, &annotator);

    for (lost, applied, note) in [
        (Lost::ByRevocation, false, "mark lost before dispatch"),
        (Lost::AfterQueueing, true, "mark lost after queueing"),
    ] {
        lose_call(
            &mut app,
            &ctx,
            &directory,
            &annotator,
            "attention.mark.create",
            json!({ "note": note }),
            lost,
        );
        let notes = readback(&mut app, &ctx, &mut reader, "attention.mark.create");
        assert_eq!(
            count_of(&notes, &json!(note)),
            usize::from(applied),
            "attention.mark.create, lost {lost:?}: the readback says applied = {applied}"
        );
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// A lost attach resolves by a script slot the pre-call reading lacked; a lost
/// detach by the slot it named.
#[test]
fn an_interrupted_script_attach_or_detach_is_resolved_by_its_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-script");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let annotator = options("annotator", ANNOTATE_SCOPES);
    // Listed before any call is lost, so the revocation below can never
    // mistake the reader for the connection it withdraws.
    let (mut reader, _) = connect_listed(&mut app, &ctx, &directory, &annotator);
    let script = json!({
        "name": "agent ema",
        "source": "//@version=5\nindicator(\"agent ema\")\nplot(close)\n",
    });

    for (lost, applied) in [(Lost::ByRevocation, false), (Lost::AfterQueueing, true)] {
        let before = readback(&mut app, &ctx, &mut reader, "indicator.script.attach");
        lose_call(
            &mut app,
            &ctx,
            &directory,
            &annotator,
            "indicator.script.attach",
            script.clone(),
            lost,
        );
        let after = readback(&mut app, &ctx, &mut reader, "indicator.script.attach");
        assert_eq!(
            after.len(),
            before.len() + usize::from(applied),
            "indicator.script.attach, lost {lost:?}: the readback says applied = {applied}"
        );
    }

    let attached = remote_call(
        &mut app,
        &ctx,
        &mut reader,
        "indicator.script.attach",
        script,
    );
    let slot = success_result(&attached)["slot_id"].clone();
    for (lost, applied) in [(Lost::ByRevocation, false), (Lost::AfterQueueing, true)] {
        lose_call(
            &mut app,
            &ctx,
            &directory,
            &annotator,
            "indicator.script.detach",
            json!({ "slot_id": slot }),
            lost,
        );
        let detached = readback(&mut app, &ctx, &mut reader, "indicator.script.detach");
        assert_eq!(
            count_of(&detached, &slot),
            usize::from(applied),
            "indicator.script.detach, lost {lost:?}: the readback says applied = {applied}"
        );
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// A notification leaves nothing on the chart to read, so the journal entry
/// it appends is its readback — for every channel, the sound included.
#[test]
fn an_interrupted_notification_is_resolved_by_its_readback() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-notify");
    grant_annotate_for_test(&mut app, "all-reads,annotate-tier");
    enable_test_gateway(&mut app, &ctx, &directory, 8);
    let annotator = options("annotator", ANNOTATE_SCOPES);
    // Listed before any call is lost, so the revocation below can never
    // mistake the reader for the connection it withdraws.
    let (mut reader, _) = connect_listed(&mut app, &ctx, &directory, &annotator);

    for capability in ["notify.popup", "notify.toast", "notify.sound"] {
        for (lost, applied) in [(Lost::ByRevocation, false), (Lost::AfterQueueing, true)] {
            let message = format!("{capability} lost {lost:?}");
            lose_call(
                &mut app,
                &ctx,
                &directory,
                &annotator,
                capability,
                json!({ "message": message }),
                lost,
            );
            let messages = readback(&mut app, &ctx, &mut reader, capability);
            assert_eq!(
                count_of(&messages, &json!(message)),
                usize::from(applied),
                "{capability}, lost {lost:?}: the readback says applied = {applied}"
            );
        }
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

// ---------------------------------------------------------------------------
// Unreachable: trade
// ---------------------------------------------------------------------------

/// The `trade.*` rows say no grant reaches them. With every scope the panel
/// can tick — `trade` included — and the highest ceiling a grant can hand
/// out, every trade capability is refused before the application sees it,
/// with a key and without one, and nothing is recorded in the ticket's trail.
#[test]
fn no_production_grant_reaches_a_trade_capability_keyed_or_not() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("retry-trade-unreachable");
    grant_annotate_for_test(
        &mut app,
        "all-reads,observe.paper,annotate-tier,cockpit,cockpit.layout,cockpit.recover,trade",
    );
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut extra = vec![
        "observe.paper",
        "cockpit",
        "cockpit.layout",
        "cockpit.recover",
        "trade",
    ];
    extra.extend_from_slice(ANNOTATE_SCOPES);
    let mut client = connect(&directory, &options("cockpit", &extra));
    assert!(
        !client
            .handshake()
            .effective_scopes
            .iter()
            .any(|scope| scope.as_str() == "trade"),
        "the handshake drops the scope no grantable ceiling holds"
    );
    let tickets_before = readback(&mut app, &ctx, &mut client, "trade.instrument.set_money").len();

    // The trade tier: `trade.*`, and the script call that can start orders.
    let action_set = quantick_control_handlers::strategy_desk::ACTION_SET_CAPABILITY_ID;
    let trade_rows = (retry_matrix::READBACKS.iter())
        .filter(|row| row.capability.starts_with("trade.") || row.capability == action_set);
    for (index, row) in trade_rows.enumerate() {
        for keyed in [false, true] {
            let (response, served) = if keyed {
                keyed_call(
                    &mut app,
                    &mut client,
                    &format!("trade-{index}"),
                    row.capability,
                    json!({}),
                    &format!("trade-key-{index}"),
                )
            } else {
                unkeyed_call(&mut app, &mut client, row.capability, json!({}))
            };
            assert!(
                served.is_empty(),
                "{} reached the application",
                row.capability
            );
            let code = error_code(&response).expect("refused");
            assert!(
                code == codes::SCOPE_DENIED || code == codes::PERMISSION_DENIED,
                "{} (keyed: {keyed}) is refused on authority, not on its input: {code}",
                row.capability
            );
        }
    }
    assert_eq!(
        readback(&mut app, &ctx, &mut client, "trade.instrument.set_money").len(),
        tickets_before,
        "nothing reached the ticket"
    );
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// Focus on a pane that is not on screen is refused, never reported as a
/// change `focused_side` would then answer with another pane; a drawn pane,
/// the bottom chart with the flow pane put away included, takes it.
#[test]
fn layout_focus_refuses_a_hidden_pane_and_takes_a_drawn_one() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    app.active_tab_mut().canvas.fold(true, true);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("layout-focus-hidden");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    let (hidden, _) = unkeyed_call_at(
        &mut app,
        &mut client,
        "layout.focus.set",
        LAYOUT_V2,
        json!({ "pane": "0" }),
    );
    assert_eq!(error_code(&hidden), Some(codes::INVALID_REQUEST));
    let (bottom, _) = unkeyed_call_at(
        &mut app,
        &mut client,
        "layout.focus.set",
        LAYOUT_V2,
        json!({ "pane": "2" }),
    );
    success_result(&bottom);
    run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().focused_side(), PaneSide::Time(1));
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// On the flow pane alone there is nothing to fold, and the four collapse
/// calls answer as they always have: the context column's two succeed with
/// `changed: false`, the flow pane's two refuse as a bad request. No new
/// refusal reaches a v2 caller (contract section 4).
#[test]
fn a_collapse_with_nothing_to_fold_answers_as_before() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("layout-nothing-to-fold");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    for capability in ["layout.pane.collapse", "layout.pane.expand"] {
        let (answer, _) = unkeyed_call_at(&mut app, &mut client, capability, LAYOUT_V2, json!({}));
        let ResponseOutcome::Success { result } = &answer.outcome else {
            panic!("{capability} answers success: {:?}", answer.outcome);
        };
        assert_eq!(result["changed"], json!(false), "{capability}");
        assert_eq!(result["collapsed"], json!(false), "{capability}");
    }
    for capability in ["layout.flow.collapse", "layout.flow.expand"] {
        let (answer, _) = unkeyed_call_at(&mut app, &mut client, capability, LAYOUT_V2, json!({}));
        assert_eq!(
            error_code(&answer),
            Some(codes::INVALID_REQUEST),
            "{capability}"
        );
        let error = response_error(&answer);
        assert_eq!(
            error.message,
            "the flow pane has no right rail in this layout"
        );
        assert_eq!(error.context.details, None, "{capability}: no refusal code");
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}

/// On a charts-only layout every chart is a context chart, and expanding the
/// context brings back the ones a drag folded, at the shares they had, as
/// `canvas.pane.restore` would: a silent `changed: false` there left the
/// rail standing. A second expand finds nothing folded.
#[test]
fn expanding_a_charts_only_layout_reopens_its_rails() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(4);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("layout-expand-charts-only");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut client = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.layout"]),
    );
    for id in [
        "charts-2", "charts-3", "charts-4", "charts-5", "charts-6", "charts-7", "charts-8",
    ] {
        _ = crate::tab::layout::pick(
            app.active_tab_mut(),
            crate::canvas_layout::preset(id).expect("registered"),
        );
        for _ in 0..3 {
            run_frame(&mut app, &ctx);
        }
        let area = app.active_tab().canvas.last_canvas;
        let whole = quantick_workspace::canvas::CanvasRect::new(
            area.left(),
            area.top(),
            area.width(),
            area.height(),
        );
        let seam = quantick_workspace::canvas::SeamAddress {
            path: Vec::new(),
            index: 0,
        };
        (app.active_tab_mut().canvas.state)
            .step_seam_drag(&mut None, (&seam, -10_000.0, true), whole)
            .expect("the first seam folds");
        run_frame(&mut app, &ctx);
        assert!(!app.active_tab().canvas.state.railed().is_empty(), "{id}");
        for changed in [true, false] {
            let (answer, _) = unkeyed_call_at(
                &mut app,
                &mut client,
                "layout.pane.expand",
                LAYOUT_V2,
                json!({}),
            );
            let result = success_result(&answer);
            assert_eq!(result["changed"], json!(changed), "{id}: {result}");
            run_frame(&mut app, &ctx);
            let state = &app.active_tab().canvas.state;
            assert!(state.railed().is_empty(), "{id}: every rail reopened");
        }
    }
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}
