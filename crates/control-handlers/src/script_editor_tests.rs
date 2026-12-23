//! `indicator.script_editor.set` through the fake window.
use super::*;
use crate::test_support::FakeWindow;
use crate::test_support::call_as_assistant;
use serde_json::{Value, json};

fn call(window: &mut FakeWindow, input: &Value) -> Result<Value, ControlError> {
    call_as_assistant::<Edit, _>(window, input)
}

#[test]
fn a_page_out_of_range_never_reaches_the_owner() {
    let mut window = FakeWindow::new(Vec::new());
    let input = json!({ "operation": { "action": "add_to_chart", "id": "a.pine" }, "limit": 0 });
    let error = call(&mut window, &input).unwrap_err();
    assert_eq!(error.message, "limit must be in 1..=64");
    assert!(window.indicators.added.is_empty());
}

#[test]
fn add_to_chart_reaches_the_library_owner() {
    let mut window = FakeWindow::new(Vec::new());
    let input = json!({ "operation": { "action": "add_to_chart", "id": "a.pine" } });
    call(&mut window, &input).unwrap();
    assert_eq!(window.indicators.added, ["a.pine"]);
}

#[test]
fn the_owners_refusal_is_typed() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.refusal = Some(IndicatorRefusal::ScriptNotOpen);
    let input = json!({ "operation": { "action": "save" } });
    let error = call(&mut window, &input).unwrap_err();
    assert_eq!(error.message, IndicatorRefusal::ScriptNotOpen.reason());
}

#[test]
fn run_writes_only_a_library_draft_its_file_does_not_hold() {
    let document = |read_only| ScriptDocument {
        id: "ema.js".into(),
        title: "EMA".into(),
        source: "old".into(),
        read_only,
    };
    let add =
        json!({"operation": {"action": "add_to_chart", "id": "ema.js"}, "offset": 0, "limit": 1});
    let save = json!({"name": "ema.js", "source": "new", "role": "indicator",
        "replace": true, "attach": true, "tab_id": null});
    let saved = json!({"operation": {"action": "save"}, "offset": 0, "limit": 1});
    let added = vec![("indicator.library.edit", add)];
    for (read_only, on_file, expected) in [
        (true, false, added.clone()),
        (false, true, added),
        (
            false,
            false,
            vec![("script.save", save), ("indicator.library.edit", saved)],
        ),
    ] {
        let calls = run_by_hand(&document(read_only), "new", on_file);
        let calls: Vec<_> = calls
            .into_iter()
            .map(|call| (call.id, call.input))
            .collect();
        assert_eq!(calls, expected, "read_only {read_only}, on_file {on_file}");
    }
}
