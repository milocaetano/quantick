//! Durable per-indicator price-hover guide, shared by UI and automation.
use crate::call::answer;
use crate::indicator_host::IndicatorControlHost;
use crate::tabs::JournalAccess;
use crate::wire::indicator_guide::{
    INDICATOR_GUIDE, INDICATOR_GUIDE_EVENT_KIND, IndicatorGuideInput, IndicatorGuideResult,
};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::{authority::SCRIPT_MODULE_ID, journal::NewEvent};
use serde_json::Value;

/// Dock the guide call.
pub fn register<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<IndicatorGuideInput, IndicatorGuideResult>(&INDICATOR_GUIDE),
        set,
    )
}

fn set<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: IndicatorGuideInput = serde_json::from_value(input.clone())
        .map_err(|error| ControlError::invalid_request(error.to_string()))?;
    host.indicators().set_indicator_guide(
        input.tab_id.get(),
        input.pane_id.get(),
        input.slot_id.get(),
        input.enabled,
    )?;
    let result = IndicatorGuideResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        slot_id: input.slot_id,
        enabled: input.enabled,
    };
    let payload = serde_json::json!({ "indicator_guide": result });
    access.record_event(NewEvent::by(
        SCRIPT_MODULE_ID,
        INDICATOR_GUIDE_EVENT_KIND,
        actor,
        payload,
    ));
    answer(&result)
}

#[cfg(test)]
#[path = "indicator_guide_tests.rs"]
mod tests;
