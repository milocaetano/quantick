use super::*;

#[test]
fn scoped_report_launches_use_the_registered_session_action() {
    for (value, expected) in [
        (
            "session:broker/WINZ26/a.csv",
            serde_json::json!({"action":"session", "session":"broker/WINZ26/a.csv"}),
        ),
        (
            "day:2026-11-18:WINZ26/a.csv",
            serde_json::json!({"action":"day", "day":"2026-11-18", "session":"WINZ26/a.csv"}),
        ),
    ] {
        let call = session_report(value).expect("a readable report");
        assert_eq!(call.id, session_reports::REPORT_OPEN_CAPABILITY_ID);
        assert_eq!(call.version, 1);
        assert_eq!(call.input, expected);
    }
    assert!(session_report("1").is_none());
    assert!(session_report("session:").is_none());
}

#[test]
fn a_list_reads_as_its_calls_in_order_on_the_named_pane() {
    let list = r#"[
        {"id": "layers.visibility.set", "input":
            {"tab_id": {tab_id}, "pane_id": {pane_id}, "layer_id": "heatmap", "visible": true}},
        {"id": "desk.save"},
        {"id": "layout.flow.collapse", "version": 2}
    ]"#;
    let calls = listed(list, (3, 7)).expect("a readable list");
    let layer = quantick_layers::ChartLayer::Heatmap;
    let plain = |id, version| Invoke {
        id,
        version,
        input: json!({}),
    };
    assert_eq!(
        calls,
        [
            crate::layers::layer_call((3, 7), layer, true),
            plain("desk.save", CAPABILITY_VERSION),
            plain("layout.flow.collapse", 2),
        ]
    );
}

#[test]
fn a_list_with_one_unreadable_entry_is_refused_whole() {
    for list in [
        "",
        "1",
        r#"{"id": "desk.save"}"#,
        r#"[{"id": "desk.save"}, {"input": {}}]"#,
        r#"[{"id": "desk.save", "inputs": {}}]"#,
        r#"[{"id": "desk.save", "input": {"tab_id": {tab}}}]"#,
    ] {
        assert!(listed(list, (1, 1)).is_err(), "{list}");
    }
}

#[test]
fn a_layout_tab_switches_to_a_known_name_and_creates_an_unknown_one() {
    assert_eq!(
        layout_tab("Scalp", true).id,
        workspace::TAB_SWITCH_CAPABILITY_ID
    );
    let call = layout_tab("Scalp", false);
    assert_eq!(call.id, workspace::TAB_CREATE_CAPABILITY_ID);
    assert_eq!(call.input, json!({ "name": "Scalp" }));
}

/// A launch hook's value is a published surface: the call it makes, its
/// version and its input stay as they are.
#[test]
fn each_launch_value_makes_its_exact_call() {
    for (call, id, input) in [
        (
            Some(layout_tab("Scalp", true)),
            "layout.tab.switch",
            json!({ "name": "Scalp" }),
        ),
        (
            Some(layout_tab("Scalp", false)),
            "layout.tab.create",
            json!({ "name": "Scalp" }),
        ),
        (
            session_report("session:WINZ26/a.csv"),
            "session.report.open",
            json!({ "action": "session", "session": "WINZ26/a.csv" }),
        ),
    ] {
        let expected = Invoke {
            id,
            version: 1,
            input,
        };
        assert_eq!(call, Some(expected), "{id}");
    }
}
