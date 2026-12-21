//! `indicator.picker.set` through the fake window.
use super::*;
use crate::test_support::{FakeAccess, FakeWindow};
use serde_json::json;

#[test]
fn the_picker_answers_and_is_journaled() {
    let set = crate::call::handler::<Set, FakeWindow, FakeAccess>();
    let mut window = FakeWindow::new(Vec::new());
    let mut access = FakeAccess::with_budget(0);
    let input = json!({ "operation": { "action": "open" }, "offset": 4 });
    let result = set(&mut window, &mut access, &FakeWindow::assistant(), &input).unwrap();
    assert_eq!(
        (&result["open"], &result["tab_id"]),
        (&json!(true), &json!("1"))
    );
    assert_eq!(access.events.len(), 1);
}

#[test]
fn a_refused_request_keeps_the_old_sitting_across_a_focus_change() {
    let set = crate::call::handler::<Set, FakeWindow, FakeAccess>();
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.picker.open((1, 5));
    let mut access = FakeAccess::with_budget(0);
    let input =
        json!({ "operation": { "action": "search", "query": "a".repeat(257), "category": "all" } });
    let error = set(&mut window, &mut access, &FakeWindow::assistant(), &input).unwrap_err();
    assert_eq!(error.message, "query exceeds 256 bytes");
    assert_eq!(window.indicators.picker.target, Some((1, 5)));
    assert!(access.events.is_empty());
    let inspect = json!({ "operation": { "action": "inspect" } });
    let result = set(&mut window, &mut access, &FakeWindow::assistant(), &inspect).unwrap();
    assert_eq!(result["open"], false);
}
