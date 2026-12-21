//! The drawing edit calls docked through the fake window: who may rename, the
//! refusals a client branches on, and the journal each call leaves.
use super::*;
use crate::test_support::{FakeAccess, FakePane, FakeTab, FakeWindow};
use quantick_control::envelope::ActorContext;
use quantick_control::error::codes;
use quantick_drawings::{ChartPoint, DRAWING_TOOLS, DrawingBand, DrawingStyle, NewDrawing};
use serde_json::{Value, json};

/// One tab (id 1) whose pane (id 2) holds two horizontal lines: the first
/// the trader's own, the second placed by `author`. Answers their ids.
fn window(author: Option<DrawingAuthor>) -> (FakeWindow, [u64; 2]) {
    let mut pane = FakePane::with_trades(2, 50, []);
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .unwrap();
    let fresh =
        |tool: DrawingTool| NewDrawing::explicit(DrawingStyle::default(), tool.default_payload());
    for bar in [3.0, 4.0] {
        let point = ChartPoint::at_time(bar, 100.0, Some(1_000));
        assert!(
            pane.drawings
                .place_with(tool, &DrawingBand::Price, point, fresh)
        );
    }
    pane.drawings.items_mut()[1].author = author;
    let ids = [pane.drawings.items()[0].id.0, pane.drawings.items()[1].id.0];
    let mut tab = FakeTab::new(1, "BTCUSDT");
    tab.panes.push(pane);
    (FakeWindow::new(vec![tab]), ids)
}

/// The author the fake assistant's placements carry.
fn assistant() -> DrawingAuthor {
    annotation_author(&FakeAccess::with_budget(0), &FakeWindow::assistant()).unwrap()
}

fn edit(id: u64, op: Value) -> Value {
    json!({"tab_id": "1", "pane_id": "2", "drawing_id": id.to_string(), "op": op})
}

fn names(window: &FakeWindow) -> Vec<Option<String>> {
    let items = window.tabs[0].panes[0].drawings.items();
    items.iter().map(|mark| mark.name.clone()).collect()
}

/// Run `annotate.drawing.set` as the registry does.
fn one(
    host: &mut FakeWindow,
    access: &mut FakeAccess,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    crate::call::handler::<One, _, FakeAccess>()(host, access, actor, input)
}

/// Run `annotate.drawings.set_all` as the registry does.
fn all(
    host: &mut FakeWindow,
    access: &mut FakeAccess,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    crate::call::handler::<All, _, FakeAccess>()(host, access, actor, input)
}

#[test]
fn an_operator_renames_a_drawing_it_placed_and_the_journal_keeps_no_name() {
    let ((mut window, [_, placed]), actor) = (window(Some(assistant())), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    let rename = edit(placed, json!({"action": "rename", "name": "  Key level  "}));
    let answer = one(&mut window, &mut access, &actor, &rename).unwrap();
    assert_eq!(answer["changed"], true, "{answer}");
    assert_eq!(answer["action"], "rename");
    assert_eq!(names(&window)[1].as_deref(), Some("Key level"));
    let again = one(&mut window, &mut access, &actor, &rename).unwrap();
    assert_eq!(again["changed"], false);
    let event = &access.events[0];
    assert_eq!(event.module_id.as_str(), ANNOTATE_MODULE_ID);
    assert_eq!(event.kind.as_str(), DRAWING_OBJECT_EVENT_KIND);
    assert!(
        !serde_json::to_string(&event.payload)
            .unwrap()
            .contains("Key level"),
        "the name is never published"
    );
}

#[test]
fn an_operator_rename_of_a_drawing_it_did_not_place_is_refused() {
    let other = DrawingAuthor {
        actor_kind: "agent".to_owned(),
        client_name: "another client".to_owned(),
    };
    let (mut window, [own, placed]) = window(Some(other));
    let (actor, mut access) = (FakeWindow::assistant(), FakeAccess::with_budget(0));
    let before = names(&window);
    for (row, id, reason) in [
        ("the trader's", own, "drawn_by_the_trader"),
        ("another operator's", placed, "placed_by_another_operator"),
    ] {
        let rename = edit(id, json!({"action": "rename", "name": "Mine now"}));
        let refused = one(&mut window, &mut access, &actor, &rename).unwrap_err();
        assert_eq!(refused.code.as_str(), codes::PERMISSION_DENIED, "{row}");
        assert_eq!(
            refused.context.details,
            Some(json!({"reason": reason})),
            "{row}"
        );
        assert!(!refused.context.next_steps.is_empty(), "{row}: a next step");
    }
    assert_eq!(names(&window), before, "nothing renamed");
    assert!(access.events.is_empty(), "a refusal journals nothing");
}

#[test]
fn the_traders_hand_renames_any_drawing() {
    let (mut window, [own, _]) = window(None);
    let mut access = FakeAccess::with_budget(0);
    let rename = edit(own, json!({"action": "rename", "name": "Support"}));
    let answer = one(&mut window, &mut access, &FakeWindow::trader(), &rename).unwrap();
    assert_eq!(answer["changed"], true, "{answer}");
    assert_eq!(names(&window)[0].as_deref(), Some("Support"));
}

/// Lock, hide and front are reversible, so they reach the trader's own
/// drawing too; the result reads the drawing back.
#[test]
fn reversible_edits_reach_the_traders_own_drawing() {
    let ((mut window, [own, _]), actor) = (window(None), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    for (op, field) in [
        (json!({"action": "set_locked", "locked": true}), "locked"),
        (json!({"action": "set_hidden", "hidden": true}), "hidden"),
    ] {
        let answer = one(&mut window, &mut access, &actor, &edit(own, op)).unwrap();
        assert_eq!(answer[field], true, "{answer}");
        assert_eq!(answer["changed"], true, "{answer}");
    }
    let front = edit(own, json!({"action": "bring_to_front"}));
    assert_eq!(
        one(&mut window, &mut access, &actor, &front).unwrap()["changed"],
        true
    );
    let items = window.tabs[0].panes[0].drawings.items();
    assert_eq!(items.last().unwrap().id.0, own, "topmost");
    assert_eq!(access.events.len(), 3);
}

#[test]
fn malformed_and_unknown_targets_are_refused_before_any_edit() {
    let ((mut window, [own, _]), actor) = (window(None), FakeWindow::trader());
    let mut access = FakeAccess::with_budget(0);
    let long = "x".repeat(MAX_DRAWING_NAME_CHARS + 1);
    for (row, input) in [
        (
            "blank name",
            edit(own, json!({"action": "rename", "name": "  "})),
        ),
        (
            "long name",
            edit(own, json!({"action": "rename", "name": long})),
        ),
        (
            "unknown id",
            edit(99, json!({"action": "set_hidden", "hidden": true})),
        ),
        ("unknown action", edit(own, json!({"action": "delete"}))),
    ] {
        let refused = one(&mut window, &mut access, &actor, &input).unwrap_err();
        assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{row}");
    }
    let mut elsewhere = edit(own, json!({"action": "bring_to_front"}));
    elsewhere["pane_id"] = json!("9");
    assert!(one(&mut window, &mut access, &actor, &elsewhere).is_err());
    assert!(access.events.is_empty());
}

#[test]
fn show_all_and_unlock_all_reach_the_addressed_pane() {
    let ((mut window, _), actor) = (window(None), FakeWindow::assistant());
    let mut access = FakeAccess::with_budget(0);
    let drawings = &mut window.tabs[0].panes[0].drawings;
    drawings.set_all_hidden(true);
    drawings.set_all_locked(true);
    for action in ["show_all", "unlock_all"] {
        let input = json!({"tab_id": "1", "pane_id": "2", "op": {"action": action}});
        let answer = all(&mut window, &mut access, &actor, &input).unwrap();
        assert_eq!(answer["changed"], true, "{action}: {answer}");
        let again = all(&mut window, &mut access, &actor, &input).unwrap();
        assert_eq!(again["changed"], false, "{action}");
    }
    let drawings = &window.tabs[0].panes[0].drawings;
    assert!(!drawings.all_hidden());
    assert!(drawings.items().iter().all(|mark| !mark.locked));
    assert!(
        access
            .events
            .iter()
            .all(|event| event.kind.as_str() == PANE_DRAWINGS_EVENT_KIND)
    );
}
