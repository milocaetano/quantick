//! `indicator.native.*` through the fake window.
use super::wire::{EditInput, EditResult};
use super::*;
use crate::test_support::{FakeAccess, FakeWindow};
use quantick_control::envelope::ActorKind;
use quantick_control_host::authority::spec_descriptor;
use serde_json::json;

fn list_target(window: &mut FakeWindow) -> Result<Value, ControlError> {
    let input = json!({ "target": { "tab_id": "1", "pane_id": "2" } });
    let access = &mut FakeAccess::default();
    crate::call::handler::<List, FakeWindow, FakeAccess>()(
        window,
        access,
        &FakeWindow::assistant(),
        &input,
    )
}

#[test]
fn an_unknown_pane_is_refused_in_its_words() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.refusal = Some(IndicatorRefusal::UnknownTabOrPane);
    let error = list_target(&mut window).unwrap_err();
    assert_eq!(error.message, "unknown tab or pane");
}

#[test]
fn an_empty_pane_lists_nothing() {
    let mut window = FakeWindow::new(Vec::new());
    let result = list_target(&mut window).unwrap();
    assert_eq!(result["entries"], json!([]));
}

/// A saved volume indicator in slot 3, loaded or still loading.
fn volume(loaded: bool) -> (u64, quantick_stores::indicator_state::SavedIndicator, bool) {
    use quantick_stores::indicator_state::{SavedIndicator, SavedKind};
    let saved = SavedIndicator {
        kind: SavedKind::native("native.volume"),
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    };
    (3, saved, loaded)
}

fn edit_target(
    window: &mut FakeWindow,
    access: &mut crate::test_support::FakeAccess,
    operation: Value,
) -> Result<Value, ControlError> {
    let input = json!({ "target": { "tab_id": "1", "pane_id": "2" }, "operation": operation });
    crate::call::handler::<Edit, FakeWindow, FakeAccess>()(
        window,
        access,
        &FakeWindow::assistant(),
        &input,
    )
}

/// An edit asks the indicators grant and a retry key, unlike a layout edit.
#[test]
fn an_edit_needs_the_indicators_grant_and_a_key() {
    let descriptor = spec_descriptor::<EditInput, EditResult>(&wire::EDIT);
    let permissions: Vec<_> = descriptor
        .required_permissions
        .iter()
        .map(|permission| permission.as_str())
        .collect();
    assert!(
        permissions.contains(&"cockpit.indicators"),
        "{permissions:?}"
    );
    assert_eq!(
        descriptor.idempotency,
        quantick_control::registry::IdempotencyPolicy::Required
    );
}

/// Each edit is validated against the slot it names before the owner applies
/// anything; an applied edit answers its slot and is journaled once.
#[test]
fn an_edit_is_validated_before_it_is_applied_and_journaled_once() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![volume(true)];
    let mut access = crate::test_support::FakeAccess::default();
    for refused in [
        json!({"action": "add", "native_id": "native.missing"}),
        json!({"action": "set_hidden", "slot_id": "9", "hidden": true}),
        json!({"action": "set_inputs", "slot_id": "3",
            "values": {"length": {"type": "int", "value": 0}}}),
        json!({"action": "set_plot_style", "slot_id": "3", "plot": 99,
            "style": {"color": [1, 2, 3, 4]}}),
        json!({"action": "set_plot_style", "slot_id": "3", "plot": 0,
            "style": {"width": "9"}}),
    ] {
        let error = edit_target(&mut window, &mut access, refused.clone()).unwrap_err();
        assert_eq!(
            error.code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST,
            "{refused}"
        );
    }
    assert!(
        window.indicators.applied.is_empty(),
        "refused before any edit"
    );
    assert!(access.events.is_empty(), "a refusal journals nothing");

    let added = edit_target(
        &mut window,
        &mut access,
        json!({"action": "add", "native_id": "native.volume"}),
    )
    .unwrap();
    assert_eq!(
        (&added["slot_id"], &added["removed"]),
        (&json!("7"), &json!(false))
    );
    let styled = edit_target(
        &mut window,
        &mut access,
        json!({"action": "set_plot_style", "slot_id": "3", "plot": 0,
            "style": {"visible": true, "color": [10, 20, 30, 125], "width": "2.5"}}),
    )
    .unwrap();
    assert_eq!(styled["slot_id"], "3");
    let removed = edit_target(
        &mut window,
        &mut access,
        json!({"action": "remove", "slot_id": "3"}),
    )
    .unwrap();
    assert_eq!(removed["removed"], true);
    let applied: Vec<_> = window
        .indicators
        .applied
        .iter()
        .map(|(slot, edit)| (*slot, matches!(edit, wire::Prepared::Remove)))
        .collect();
    assert_eq!(applied, [(None, false), (Some(3), false), (Some(3), true)]);
    // The retry matrix reconciles an edit by this event's slot.
    let slots: Vec<_> = access
        .events
        .iter()
        .map(|event| {
            assert_eq!(event.kind.as_str(), wire::EVENT);
            event.payload["native_indicator"]["slot_id"].clone()
        })
        .collect();
    assert_eq!(
        slots,
        [json!("7"), json!("3"), json!("3")],
        "one event per applied edit"
    );
}

/// Style and visibility wait for the slot to load; inputs do not.
#[test]
fn style_and_visibility_wait_for_the_indicator_to_load() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![volume(false)];
    let mut access = crate::test_support::FakeAccess::default();
    for waiting in [
        json!({"action": "set_hidden", "slot_id": "3", "hidden": true}),
        json!({"action": "set_plot_style", "slot_id": "3", "plot": 0,
            "style": {"visible": false}}),
    ] {
        let error = edit_target(&mut window, &mut access, waiting.clone()).unwrap_err();
        assert!(
            error.message.contains("load"),
            "{waiting}: {}",
            error.message
        );
    }
    edit_target(
        &mut window,
        &mut access,
        json!({"action": "set_inputs", "slot_id": "3",
            "values": {"length": {"type": "int", "value": 17}}}),
    )
    .unwrap();
    assert_eq!(window.indicators.applied.len(), 1);
}

/// The trader's own script in slot 5, loaded.
fn script() -> (u64, quantick_stores::indicator_state::SavedIndicator, bool) {
    use quantick_stores::indicator_state::{SavedIndicator, SavedKind};
    let saved = SavedIndicator {
        kind: SavedKind::Script {
            name: "mine.pine".into(),
        },
        hidden: false,
        mouse_vertical_line: false,
        inputs: Vec::new(),
        plot_styles: Vec::new(),
    };
    (5, saved, true)
}

fn set_slot(
    window: &mut FakeWindow,
    access: &mut crate::test_support::FakeAccess,
    slot: &str,
    op: Value,
) -> Result<Value, ControlError> {
    let input = json!({ "target": { "tab_id": "1", "pane_id": "2" }, "slot_id": slot, "op": op });
    crate::call::handler::<SlotSet, FakeWindow, FakeAccess>()(
        window,
        access,
        &FakeWindow::assistant(),
        &input,
    )
}

/// What the owner was asked to apply: slot, and the hidden state set or
/// `None` for a removal.
fn applied(window: &FakeWindow) -> Vec<(Option<u64>, Option<bool>)> {
    let effect = |edit: &wire::Prepared| match edit {
        wire::Prepared::Hidden(hidden) => Some(*hidden),
        wire::Prepared::Remove => None,
        _ => panic!("indicator.slot.set applies only visibility and removal"),
    };
    let applied = window.indicators.applied.iter();
    applied.map(|(slot, edit)| (*slot, effect(edit))).collect()
}

/// The slot call asks the same consent as the native edit, and an explicit
/// set takes an optional retry key.
#[test]
fn a_slot_set_asks_the_native_edits_consent_and_takes_an_optional_key() {
    let slot = spec_descriptor::<wire::SlotSetInput, EditResult>(&wire::SLOT_SET);
    let edit = spec_descriptor::<EditInput, EditResult>(&wire::EDIT);
    assert_eq!(slot.required_permissions, edit.required_permissions);
    assert_eq!(slot.risk_flags, edit.risk_flags);
    assert_eq!(slot.effect, edit.effect);
    assert_eq!(slot.reversible, edit.reversible);
    assert_eq!(
        slot.idempotency,
        quantick_control::registry::IdempotencyPolicy::Optional
    );
}

#[test]
fn a_script_slot_hides_and_shows() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![script()];
    let mut access = crate::test_support::FakeAccess::default();
    for hidden in [true, false] {
        let answer = set_slot(
            &mut window,
            &mut access,
            "5",
            json!({"action": "set_hidden", "hidden": hidden}),
        )
        .unwrap();
        assert_eq!(answer["removed"], false, "hidden = {hidden}");
    }
    assert_eq!(
        applied(&window),
        [(Some(5), Some(true)), (Some(5), Some(false))]
    );
    let slots: Vec<_> = access
        .events
        .iter()
        .map(|event| {
            assert_eq!(event.kind.as_str(), wire::SLOT_EVENT);
            event.payload["indicator_slot"]["slot_id"].clone()
        })
        .collect();
    assert_eq!(slots, [json!("5"), json!("5")], "one event per applied set");
}

/// Detach refuses the trader's own script; this consented call removes it.
#[test]
fn a_traders_script_is_removed() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![script()];
    let mut access = crate::test_support::FakeAccess::default();
    let answer = set_slot(&mut window, &mut access, "5", json!({"action": "remove"})).unwrap();
    assert_eq!(
        (&answer["slot_id"], &answer["removed"]),
        (&json!("5"), &json!(true))
    );
    assert_eq!(applied(&window), [(Some(5), None)]);
    assert_eq!(access.events.len(), 1);
}

/// An unknown slot, open settings or a stray field refuse before any edit.
#[test]
fn a_slot_set_is_refused_before_any_edit() {
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![script(), volume(true)];
    let mut access = crate::test_support::FakeAccess::default();
    for (slot, settings_open, op, says) in [
        (
            "9",
            false,
            json!({"action": "set_hidden", "hidden": true}),
            "saved",
        ),
        ("9", false, json!({"action": "remove"}), "saved"),
        (
            "5",
            true,
            json!({"action": "set_hidden", "hidden": true}),
            "close",
        ),
        ("5", true, json!({"action": "remove"}), "close"),
        (
            "5",
            false,
            json!({"action": "remove", "slot_id": "3"}),
            "slot_id",
        ),
    ] {
        window.indicators.settings_open = settings_open;
        let error = set_slot(&mut window, &mut access, slot, op.clone()).unwrap_err();
        assert_eq!(
            error.code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST,
            "{op}"
        );
        assert!(error.message.contains(says), "{op}: {}", error.message);
    }
    assert!(
        window.indicators.applied.is_empty(),
        "refused before any edit"
    );
    assert!(access.events.is_empty(), "a refusal journals nothing");
}

/// On a native slot, loaded or loading, each operation answers, refuses and
/// applies exactly as `indicator.native.edit`'s twin does.
#[test]
fn native_slots_answer_exactly_as_the_native_edit_does() {
    for loaded in [true, false] {
        for (op, twin) in [
            (
                json!({"action": "set_hidden", "hidden": true}),
                json!({"action": "set_hidden", "slot_id": "3", "hidden": true}),
            ),
            (
                json!({"action": "remove"}),
                json!({"action": "remove", "slot_id": "3"}),
            ),
        ] {
            let row = format!("loaded = {loaded}, {op}");
            let mut access = crate::test_support::FakeAccess::default();
            let mut by_slot = FakeWindow::new(Vec::new());
            by_slot.indicators.saved = vec![volume(loaded)];
            let mut by_edit = FakeWindow::new(Vec::new());
            by_edit.indicators.saved = vec![volume(loaded)];
            let slot = set_slot(&mut by_slot, &mut access, "3", op).map_err(|e| e.message);
            let edit = edit_target(&mut by_edit, &mut access, twin).map_err(|e| e.message);
            assert_eq!(slot, edit, "{row}");
            assert_eq!(applied(&by_slot), applied(&by_edit), "{row}");
        }
    }
}

/// Each toolbar act's call, run by the trader's hand, journals the row the
/// agent's same call journals, under the trader's actor.
#[test]
fn each_toolbar_indicator_act_journals_the_agents_row_by_hand() {
    use quantick_control::envelope::ActorKind;
    let mut actions = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut actions).unwrap();
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![volume(true)];
    for call in [
        wire::add(1, 2, "native.volume"),
        wire::set_slot(1, 2, 3, wire::SlotOp::SetHidden { hidden: true }),
        wire::set_slot(1, 2, 3, wire::SlotOp::SetHidden { hidden: false }),
        wire::set_slot(1, 2, 3, wire::SlotOp::Remove {}),
    ] {
        let action = actions.lookup(call.id, call.version).unwrap();
        let [agent, hand] = [FakeWindow::assistant(), FakeWindow::trader()].map(|actor| {
            let mut access = FakeAccess::default();
            (action.handler)(&mut window, &mut access, &actor, &call.input).unwrap();
            assert_eq!(access.events.len(), 1, "{}: one row", call.id);
            access.events.remove(0)
        });
        let row = |event: &quantick_control_host::journal::NewEvent| {
            (
                event.module_id.clone(),
                event.kind.clone(),
                event.payload.clone(),
            )
        };
        assert_eq!(row(&hand), row(&agent), "{}", call.id);
        let kind =
            |event: &quantick_control_host::journal::NewEvent| event.actor.clone().unwrap().kind;
        assert_eq!(
            (kind(&agent), kind(&hand)),
            (ActorKind::Agent, ActorKind::HumanUi)
        );
    }
}

/// With the settings dialog open the trader's own hand still edits, as the
/// toolbar always did; an agent's same edit waits for it to close.
#[test]
fn an_open_settings_dialog_refuses_the_agent_but_not_the_hand() {
    let mut actions = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut actions).unwrap();
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![volume(true)];
    window.indicators.settings_open = true;
    for call in [
        wire::add(1, 2, "native.volume"),
        wire::set_slot(1, 2, 3, wire::SlotOp::SetHidden { hidden: true }),
        wire::set_slot(1, 2, 3, wire::SlotOp::Remove {}),
    ] {
        let action = actions.lookup(call.id, call.version).unwrap();
        let mut run =
            |actor| (action.handler)(&mut window, &mut FakeAccess::default(), &actor, &call.input);
        let refused = run(FakeWindow::assistant()).unwrap_err();
        assert!(
            refused.message.contains("close indicator settings"),
            "{}",
            call.id
        );
        run(FakeWindow::trader()).unwrap();
    }
    assert_eq!(
        window.indicators.applied.len(),
        3,
        "only the hand's applied"
    );
}

/// A replayed recording re-injects the hand's act as automation's, and the
/// call asks the recorded run whose hand it was: the trader's act still goes
/// through an open settings dialog, an agent's still waits.
#[test]
fn a_replayed_hand_act_keeps_the_hands_exemption_from_open_settings() {
    let mut actions = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut actions).unwrap();
    let mut window = FakeWindow::new(Vec::new());
    window.indicators.saved = vec![volume(true)];
    window.indicators.settings_open = true;
    let call = wire::set_slot(1, 2, 3, wire::SlotOp::SetHidden { hidden: true });
    let action = actions.lookup(call.id, call.version).unwrap();
    let mut automation = FakeWindow::assistant();
    automation.actor_kind = ActorKind::Automation;
    let mut run = |recorded: Option<ActorKind>| {
        let mut access = FakeAccess {
            replayed: recorded.map(|kind| (kind, "recorded".to_owned())),
            ..FakeAccess::default()
        };
        (action.handler)(&mut window, &mut access, &automation, &call.input)
    };
    assert!(run(None).is_err(), "unrecorded automation waits");
    assert!(
        run(Some(ActorKind::Agent)).is_err(),
        "a replayed agent waits"
    );
    run(Some(ActorKind::HumanUi)).expect("a replayed hand goes through");
}
