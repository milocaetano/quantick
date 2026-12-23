//! `indicator.script.attach` and `.detach` through the fake window: the
//! load gate, the operator's authorship and the trader's own slot.
use super::*;
use crate::script_strategy::tests::{Window, window as unlent};
use crate::script_tools::tests::ENGINE;
use crate::test_support::{FakeAccess, FakeWindow};
use quantick_control::envelope::ActorKind;
use quantick_control::error::codes;
use serde_json::json;

const SOURCE: &str = "indicator(\"fake\");\nplot(close[0], \"close\");\n";

/// A window lending the fake engine.
fn window() -> Window {
    let mut window = unlent();
    window.runtime = Some(&ENGINE);
    window
}

fn attach_as(window: &mut Window, access: &mut FakeAccess) -> Result<Value, ControlError> {
    let input = json!({ "name": "fake.js", "source": SOURCE });
    crate::call::handler::<Attach, Window, FakeAccess>()(
        window,
        access,
        &FakeWindow::assistant(),
        &input,
    )
}

fn detach_slot(window: &mut Window, access: &mut FakeAccess) -> Result<Value, ControlError> {
    let input = json!({ "slot_id": "0" });
    crate::call::handler::<Detach, Window, FakeAccess>()(
        window,
        access,
        &FakeWindow::assistant(),
        &input,
    )
}

#[test]
fn an_agents_script_is_an_operators_and_detaches() {
    let mut window = window();
    let mut access = FakeAccess::with_budget(0);
    let attached = attach_as(&mut window, &mut access).expect("a script that loads attaches");
    assert_eq!(attached["slot_id"], "0");
    assert!(
        window.indicators.attached[0].2,
        "an agent's script is an operator's"
    );

    let detached = detach_slot(&mut window, &mut access).expect("the operator's own slot");
    assert_eq!(detached["detached"], true);
    assert_eq!(access.events.len(), 2, "attach and detach are journaled");
    for event in &access.events {
        assert_eq!(
            event.payload["script"]["slot_id"], "0",
            "the readback field"
        );
    }
}

#[test]
fn a_replayed_hand_attaches_as_the_recorded_actor() {
    let mut window = window();
    let mut access = FakeAccess::with_budget(0);
    access.replayed = Some((ActorKind::HumanUi, "trader".to_owned()));
    attach_as(&mut window, &mut access).unwrap();
    assert!(
        !window.indicators.attached[0].2,
        "the trader's own hand, replayed"
    );

    let error = detach_slot(&mut window, &mut access).expect_err("the trader's own slot");
    assert_eq!(error.code.as_str(), codes::PERMISSION_DENIED);
}

#[test]
fn a_script_that_does_not_load_never_reaches_the_owner() {
    let mut window = window();
    let mut access = FakeAccess::with_budget(0);
    let input = json!({ "name": "broken.js", "source": "indicator('x');\nconst = ;" });
    let attach = crate::call::handler::<Attach, Window, FakeAccess>();
    let error = attach(&mut window, &mut access, &FakeWindow::assistant(), &input)
        .expect_err("a syntax error is refused");
    assert_eq!(error.code.as_str(), codes::INVALID_REQUEST);
    let details = error.context.details.expect("the diagnostics are data");
    let first = &details["diagnostics"][0];
    assert_eq!(
        (&first["code"], &first["line"]),
        (&json!("JS_SYNTAX"), &json!(2))
    );
    assert!(window.indicators.attached.is_empty());
    assert!(access.events.is_empty());
}

#[test]
fn nothing_to_detach_journals_nothing() {
    let mut window = window();
    let mut access = FakeAccess::with_budget(0);
    let detached = detach_slot(&mut window, &mut access).unwrap();
    assert_eq!(detached["detached"], false);
    assert!(access.events.is_empty());
}

#[test]
fn a_pine_name_or_a_window_with_no_engine_attaches_nothing() {
    let rows = [
        (
            "a Pine name",
            window(),
            "mine.pine",
            "Pine is no longer supported; convert the script to JavaScript (.js)",
        ),
        (
            "no engine",
            unlent(),
            "mine.js",
            "this window runs no JavaScript",
        ),
    ];
    for (row, mut window, name, expected) in rows {
        let mut access = FakeAccess::with_budget(0);
        let input = json!({ "name": name, "source": SOURCE });
        let attach = crate::call::handler::<Attach, Window, FakeAccess>();
        let error =
            attach(&mut window, &mut access, &FakeWindow::assistant(), &input).expect_err(row);
        assert_eq!(error.message, expected, "{row}");
        assert!(window.indicators.attached.is_empty(), "{row}");
        assert!(access.events.is_empty(), "{row}");
    }
}
