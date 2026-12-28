//! `indicator.script_editor.set` through the fake window.
use super::*;
use crate::test_support::FakeWindow;
use crate::test_support::call_as_assistant;
use quantick_control_wire::script_editor::ScriptEditorAction;
use serde_json::{Value, json};

fn call(window: &mut FakeWindow, input: &Value) -> Result<Value, ControlError> {
    call_as_assistant::<Edit, _>(window, input)
}

#[test]
fn a_page_out_of_range_never_reaches_the_owner() {
    let mut window = FakeWindow::new(Vec::new());
    let input = json!({ "operation": { "action": "add_to_chart", "id": "a.js" }, "limit": 0 });
    let error = call(&mut window, &input).unwrap_err();
    assert_eq!(error.message, "limit must be in 1..=64");
    assert!(window.indicators.added.is_empty());
}

#[test]
fn add_to_chart_reaches_the_library_owner() {
    let mut window = FakeWindow::new(Vec::new());
    let input = json!({ "operation": { "action": "add_to_chart", "id": "a.js" } });
    call(&mut window, &input).unwrap();
    assert_eq!(window.indicators.added, ["a.js"]);
}

#[test]
fn the_owners_refusal_is_typed() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.refusal = Some(IndicatorRefusal::ScriptNotOpen);
    let input = json!({ "operation": { "action": "save" } });
    let error = call(&mut window, &input).unwrap_err();
    assert_eq!(error.message, IndicatorRefusal::ScriptNotOpen.reason());
}

/// The panel's calls and an agent's are one call with one owner action: a
/// built-in is only added, any other script is saved first.
#[test]
fn the_hand_and_an_agent_reach_the_owner_with_the_same_action() {
    let document = |read_only| ScriptDocument {
        id: "ema.js".into(),
        title: "EMA".into(),
        source: "old".into(),
        read_only,
    };
    let add = json!({"action": "add_to_chart", "id": "ema.js"});
    assert_eq!(run_by_hand(&document(true)).input["operation"], add);
    assert_eq!(add_by_hand(&document(false)).input["operation"], add);
    let save = run_by_hand(&document(false));
    for (by_the_hand, action) in [
        (save, ScriptEditorAction::Save),
        (
            by_hand(EditorOperation::Discard),
            ScriptEditorAction::Discard,
        ),
        (by_hand(EditorOperation::Close), ScriptEditorAction::Close),
    ] {
        let mut window = FakeWindow::new(Vec::new());
        assert_eq!(by_the_hand.id, "indicator.library.edit");
        call(&mut window, &by_the_hand.input).unwrap();
        let name = by_the_hand.input["operation"]["action"].clone();
        call(&mut window, &json!({ "operation": { "action": name } })).unwrap();
        assert_eq!(window.indicators.actions, [action.clone(), action]);
    }
}
