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
fn a_price_range_becomes_a_manual_axis_on_the_named_pane() {
    let call = price_range(" 100.5 : 102 ", 3, 7).expect("a readable range");
    assert_eq!(call.id, price_axis::PRICE_AXIS_CAPABILITY_ID);
    let input: price_axis::PriceAxisInput =
        serde_json::from_value(call.input).expect("valid input");
    assert_eq!((input.tab_id.get(), input.pane_id.get()), (3, 7));
    assert_eq!(input.mode.range().expect("finite"), Some((100.5, 102.0)));
}

#[test]
fn an_unreadable_or_inverted_price_range_is_no_call() {
    for value in [
        "",
        "100",
        "a:b",
        "102:100",
        "100:100",
        "NaN:110",
        "90:inf",
        "90:110:120",
    ] {
        assert!(price_range(value, 1, 1).is_none(), "{value:?}");
    }
}

#[test]
fn the_tape_switch_reads_on_and_off_and_nothing_else() {
    let call = tape(" off ", 2, 5).expect("off is a call");
    assert_eq!(call.id, layers::SET_VISIBILITY_CAPABILITY_ID);
    let input: layers::SetVisibilityInput =
        serde_json::from_value(call.input).expect("valid input");
    assert_eq!(input.layer_id, ChartLayer::TapeChart.id());
    assert!(!input.visible);
    assert!(tape("on", 2, 5).is_some_and(|call| call.input["visible"] == true));
    assert!(tape("1", 2, 5).is_none());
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

#[test]
fn a_switch_runs_its_call_only_on_one() {
    let id = "layout.pane.collapse";
    let call = Invoke {
        id,
        version: 1,
        input: json!({}),
    };
    assert_eq!(when_one(Some("1"), id), Some(call));
    assert_eq!(when_one(Some("0"), id), None);
    assert_eq!(when_one(Some("true"), id), None);
    assert_eq!(when_one(None, id), None);
}

/// A launch hook's value is a published surface: the call it makes, its
/// version and its input stay as they are.
#[test]
fn each_launch_value_makes_its_exact_call() {
    let collapse = workspace::COLLAPSE_CAPABILITY_ID;
    let flow_collapse = workspace::FLOW_COLLAPSE_CAPABILITY_ID;
    let save = workspace::DESK_SAVE_CAPABILITY_ID;
    let bubbles = quantick_stores::ui_state::PanelSection::Bubbles;
    for (call, id, input) in [
        (
            price_range(" 100.5 : 102 ", 3, 7),
            "chart.price_axis.set",
            json!({
                "tab_id": "3",
                "pane_id": "7",
                "mode": { "kind": "manual", "low": "100.5", "high": "102" },
            }),
        ),
        (
            tape("off", 2, 5),
            "layers.visibility.set",
            json!({ "tab_id": "2", "pane_id": "5", "layer_id": "tape_chart", "visible": false }),
        ),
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
            when_one(Some("1"), collapse),
            "layout.pane.collapse",
            json!({}),
        ),
        (
            when_one(Some("1"), flow_collapse),
            "layout.flow.collapse",
            json!({}),
        ),
        (when_one(Some("1"), save), "desk.save", json!({})),
        (
            session_report("session:WINZ26/a.csv"),
            "session.report.open",
            json!({ "action": "session", "session": "WINZ26/a.csv" }),
        ),
        (
            Some(crate::orderflow_settings::open_section(13, bubbles)),
            "orderflow.settings.open",
            json!({ "tab_id": "13", "section": "bubbles" }),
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
