//! Durable per-indicator price-hover guide, shared by UI and automation.
use crate::call::{journal_answer, parse};
use crate::indicator_host::IndicatorControlHost;
use crate::tabs::JournalAccess;
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::SCRIPT_MODULE_ID;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::indicator_guide::{
    INDICATOR_GUIDE, INDICATOR_GUIDE_EVENT_KIND, IndicatorGuideInput, IndicatorGuideResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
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
    let input: IndicatorGuideInput = parse(input)?;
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
    journal_answer(
        access,
        actor,
        SCRIPT_MODULE_ID,
        INDICATOR_GUIDE_EVENT_KIND,
        Some("indicator_guide"),
        &result,
    )
}

pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "indicator.mouse_vertical_line.toggle",
    title: "Mirror price hover into one non-price indicator pane",
    reach: "right-click menu on an indicator pane",
    keys: &[(
        Source::Authored,
        "the indicator pane's Mouse vertical line checkbox",
    )],
    mapping: Mapping::Capabilities(&["indicator.mouse_vertical_line.set"]),
}];

#[cfg(test)]
#[path = "indicator_guide_tests.rs"]
mod tests;
