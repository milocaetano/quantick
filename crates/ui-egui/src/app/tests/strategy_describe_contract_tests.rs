use crate::app::control_host::tests::fake::FakeWindow;
use crate::control::ControlAccess;
use quantick_control::error::codes::CAPABILITY_UNAVAILABLE;
use quantick_control::registry::AvailabilityStatus;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::strategy_describe as wire;
use quantick_ui_model::Slot;
use quantick_ui_model::strategy_describe::conversation::Provider as _;
use serde_json::json;

#[test]
fn registered_contracts_are_inert() {
    let mut host = FakeWindow::new();
    let effect = host.surfaces.strategy_describe.update(
        quantick_ui_model::strategy_describe::Intent::Command(
            quantick_ui_model::strategy_describe::Command::Open,
        ),
    );
    assert!(effect.model_effects.is_empty());
    let surface = &host.surfaces.strategy_describe;
    assert!(surface.supports_pass(Slot::Overlay));
    assert!(!surface.view.worker.available());
    let ids = crate::control::registered_action_versions();
    for id in [
        wire::OPEN_CAPABILITY_ID,
        wire::READ_CAPABILITY_ID,
        wire::SUBMIT_CAPABILITY_ID,
        wire::CANCEL_CAPABILITY_ID,
        wire::SAVE_CAPABILITY_ID,
    ] {
        assert!(
            ids.iter()
                .any(|(name, version)| name == id && *version == 1)
        );
    }
    let mut registry = ActionRegistry::<FakeWindow, ControlAccess>::new();
    quantick_control_handlers::strategy_describe::register(&mut registry, false).unwrap();
    let mut access = crate::control::new_access();
    let actor = FakeWindow::assistant();
    let submit = json!({"revision":"0","text":"Alert on a reversal"});
    let save = json!({"revision":"0","id":"reversal.js"});
    for (id, input) in [
        (wire::OPEN_CAPABILITY_ID, json!({})),
        (wire::READ_CAPABILITY_ID, json!({})),
        (wire::SUBMIT_CAPABILITY_ID, submit),
        (wire::CANCEL_CAPABILITY_ID, json!({"revision":"0"})),
        (wire::SAVE_CAPABILITY_ID, save),
    ] {
        let action = registry.lookup(id, 1).unwrap();
        let availability = &action.descriptor.availability;
        let answer = (action.handler)(&mut host, &mut access, &actor, &input);
        if id == wire::READ_CAPABILITY_ID {
            assert_eq!(availability.status, AvailabilityStatus::Available);
            assert_eq!(answer.unwrap()["phase"], "unavailable");
            continue;
        }
        assert_eq!(availability.status, AvailabilityStatus::Unavailable);
        let error = answer.unwrap_err();
        let reason = availability.reason_code.as_ref().unwrap().as_str();
        assert_eq!(error.context.details.unwrap()["reason_code"], reason);
        let next = availability.next_step.clone().unwrap();
        assert_eq!(error.context.next_steps, [next]);
        assert_eq!(error.code.as_str(), CAPABILITY_UNAVAILABLE);
    }
}
