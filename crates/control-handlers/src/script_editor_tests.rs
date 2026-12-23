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
fn run_saves_a_library_script_and_only_adds_a_built_in() {
    let document = |read_only| ScriptDocument {
        id: "ema.js".into(),
        title: "EMA".into(),
        source: "old".into(),
        read_only,
    };
    let edit = |operation: Value| {
        let input = json!({ "operation": operation, "offset": 0, "limit": 1 });
        ("indicator.library.edit", input)
    };
    let add = edit(json!({"action": "add_to_chart", "id": "ema.js"}));
    let save = json!({"name": "ema.js", "source": "new", "role": "indicator",
        "replace": true, "attach": true, "tab_id": null});
    let strategy = vec![
        edit(json!({"action": "replace_source", "source": "new"})),
        edit(json!({"action": "save"})),
        add.clone(),
    ];
    for (read_only, declares_strategy, expected) in [
        (true, false, vec![add]),
        (false, false, vec![("script.save", save)]),
        (false, true, strategy),
    ] {
        let calls = run_by_hand(&document(read_only), "new", declares_strategy);
        let calls: Vec<_> = calls.into_iter().map(|c| (c.id, c.input)).collect();
        assert_eq!(calls, expected, "{read_only} {declares_strategy}");
    }
}
