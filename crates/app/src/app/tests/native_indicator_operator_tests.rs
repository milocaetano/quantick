//! One agent operation on a native indicator, end to end over the loopback
//! gateway: resolve the target from public reads, act once under a key, throw
//! the receipt away, and reconcile from reads and the event journal alone.
use super::*;
use quantick_control_handlers::layout::LayoutOwner as _;

const EDIT: &str = quantick_control_handlers::wire::native_indicator::EDIT_CAPABILITY_ID;
const LIST: &str = quantick_control_handlers::wire::native_indicator::LIST_CAPABILITY_ID;
const CHANGED: &str = quantick_control_handlers::wire::native_indicator::EVENT;

/// The active tab's id and its two visible panes' ids, as `workspace.summary`
/// names them.
fn resolve_panes(app: &mut QuantickApp, client: &mut LocalClient) -> (Value, Vec<Value>) {
    let (response, _) = unkeyed_call(
        app,
        client,
        "snapshot.read",
        json!({ "scopes": ["workspace.summary"] }),
    );
    let summary = success_result(&response)["scopes"]["workspace.summary"]["value"].clone();
    let tab = summary["tabs"]
        .as_array()
        .expect("tabs")
        .iter()
        .find(|tab| tab["active"] == true)
        .expect("an active tab")
        .clone();
    let panes: Vec<_> = tab["panes"]
        .as_array()
        .expect("panes")
        .iter()
        .filter(|pane| pane["visible"] == true)
        .collect();
    assert_eq!(panes.len(), 2, "the fixture shows two panes: {tab}");
    assert_ne!(
        panes[0]["layout_id"], panes[1]["layout_id"],
        "no layout mirrors one pane's edit onto the other"
    );
    let ids = panes.iter().map(|pane| pane["pane_id"].clone()).collect();
    (tab["tab_id"].clone(), ids)
}

/// The pane's attached native slots, worker readiness removed: it settles on
/// its own and is not a committed setting.
fn committed(app: &mut QuantickApp, client: &mut LocalClient, target: &Value) -> Vec<Value> {
    let (response, _) = unkeyed_call(app, client, LIST, json!({ "target": target }));
    success_result(&response)["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .cloned()
        .map(|mut entry| {
            entry.as_object_mut().expect("an entry").remove("loaded");
            entry
        })
        .collect()
}

/// Every `indicator.native.changed` event after `cursor`.
fn changes_since(app: &mut QuantickApp, client: &mut LocalClient, cursor: &Value) -> Vec<Value> {
    let (response, _) = unkeyed_call(app, client, "events.read", json!({ "cursor": cursor }));
    let page = success_result(&response);
    assert_ne!(page["has_more"], true, "one page holds the operation");
    page["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter(|event| event["kind"] == CHANGED)
        .cloned()
        .collect()
}

#[test]
fn an_agent_flips_a_native_slot_and_reconciles_it_from_reads_alone() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = split_app(&ctx, 40);
    // Two panes on two layouts, each with the same native in the same
    // pane-local slot, so only the exact target can tell them apart.
    app.active_tab_mut().focus = PaneSide::Time(0);
    app.layout_adapter()
        .create_layout(Some("other"))
        .expect("a second layout");
    for side in [PaneSide::Time(0), PaneSide::Flow] {
        app.active_tab_mut().focus = side;
        app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    }
    settle_indicators(&mut app);
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory("native-operator");
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.indicators");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    let mut agent = connect(
        &directory,
        &options("cockpit", &["cockpit", "cockpit.indicators"]),
    );

    let (tab_id, panes) = resolve_panes(&mut app, &mut agent);
    let targets: Vec<_> = panes
        .iter()
        .map(|pane_id| json!({ "tab_id": tab_id, "pane_id": pane_id }))
        .collect();
    let (response, _) = unkeyed_call(&mut app, &mut agent, LIST, json!({ "target": targets[0] }));
    let entry = success_result(&response)["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["loaded"] == true)
        .expect("a loaded slot")
        .clone();
    let slot = entry["slot_id"].clone();
    let wanted = !entry["hidden"].as_bool().expect("hidden state");
    let target_before = committed(&mut app, &mut agent, &targets[0]);
    let other_before = committed(&mut app, &mut agent, &targets[1]);
    assert!(
        other_before.iter().any(|other| other["slot_id"] == slot),
        "the other pane holds the same slot id: {other_before:?}"
    );

    let (response, _) = unkeyed_call(
        &mut app,
        &mut agent,
        "events.read",
        json!({ "start": "latest" }),
    );
    let cursor = success_result(&response)["next_cursor"].clone();
    let payload = json!({
        "target": targets[0],
        "operation": { "action": "set_hidden", "slot_id": slot, "hidden": wanted },
    });
    let (_receipt, served) = keyed_call(
        &mut app,
        &mut agent,
        "flip-first",
        EDIT,
        payload.clone(),
        "flip",
    );
    assert!(served.iter().any(|request| request.began), "the edit ran");

    let target_after = committed(&mut app, &mut agent, &targets[0]);
    let expected: Vec<_> = target_before
        .iter()
        .cloned()
        .map(|mut entry| {
            if entry["slot_id"] == slot {
                entry["hidden"] = json!(wanted);
            }
            entry
        })
        .collect();
    assert_eq!(
        target_after, expected,
        "only the named slot's hidden state moved"
    );
    assert_eq!(
        committed(&mut app, &mut agent, &targets[1]),
        other_before,
        "the other pane keeps its slot ids and committed settings"
    );
    let changes = changes_since(&mut app, &mut agent, &cursor);
    assert_eq!(changes.len(), 1, "one change event: {changes:?}");
    let changed = &changes[0]["payload"]["native_indicator"];
    assert_eq!(
        (&changed["target"], &changed["slot_id"], &changed["removed"]),
        (&targets[0], &slot, &json!(false))
    );

    // The descriptor's retry claim: the same key on the same connection
    // replays the first answer and does not run the edit again.
    let (retry, served) = keyed_call(&mut app, &mut agent, "flip-retry", EDIT, payload, "flip");
    assert_eq!(success_result(&retry)["slot_id"], slot);
    assert!(
        served.iter().all(|request| !request.began),
        "the retry is replayed, not run"
    );
    assert_eq!(changes_since(&mut app, &mut agent, &cursor).len(), 1);
    assert_eq!(committed(&mut app, &mut agent, &targets[0]), target_after);
    disable_test_gateway(&mut app, &ctx);
    std::fs::remove_dir_all(directory).ok();
}
