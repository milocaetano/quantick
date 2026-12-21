//! Durable per-indicator price-hover guide, shared by UI and automation.
use crate::call::{Call, CallCx, CallSpec, dock_command};
use crate::indicator_host::Indicators;
use crate::lend::Lend;
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::indicator_guide::{
    GUIDE_COMMAND, INDICATOR_GUIDE, INDICATOR_GUIDE_EVENT_KIND, IndicatorGuideInput,
    IndicatorGuideResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

/// Dock the guide call, the one the pane menu invokes.
///
/// # Errors
/// The capability is already docked.
pub fn register<H: Lend<Indicators> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_command::<Set, H, A>(registry, GUIDE_COMMAND, |_| {})
}

/// `indicator.mouse_vertical_line.set`: switch one indicator's guide.
pub struct Set;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Set {
    type Input = IndicatorGuideInput;
    type Answer = IndicatorGuideResult;
    const SPEC: CallSpec = CallSpec::journaled(INDICATOR_GUIDE, INDICATOR_GUIDE_EVENT_KIND);
    fn run<A: JournalAccess>(
        input: IndicatorGuideInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<IndicatorGuideResult, ControlError> {
        host.lend().set_indicator_guide(
            input.tab_id.get(),
            input.pane_id.get(),
            input.slot_id.get(),
            input.enabled,
        )?;
        Ok(IndicatorGuideResult {
            tab_id: input.tab_id,
            pane_id: input.pane_id,
            slot_id: input.slot_id,
            enabled: input.enabled,
        })
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "indicator_guide": answer })
    }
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
