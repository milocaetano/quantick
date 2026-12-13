//! Native mutation validation and dispatch over the existing indicator owner.
use crate::call::{answer, journal_answer, parse};
use crate::indicator_host::{IndicatorControlHost, IndicatorRefusal, NativePort};
use crate::native_indicator_wire as wire;
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::Value;

/// Dock the native indicator edit and list, and the saved slot set.
pub fn register<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<wire::EditInput, wire::EditResult>(&wire::EDIT),
        edit_request,
    )?;
    registry.register(
        spec_descriptor::<wire::SlotSetInput, wire::EditResult>(&wire::SLOT_SET),
        slot_set_request,
    )?;
    registry.register(
        spec_descriptor::<wire::ListInput, wire::ListResult>(&wire::LIST),
        list_request,
    )
}

/// The page of `input.target`'s native indicators.
///
/// # Errors
///
/// The target or the page is refused.
pub fn list(
    host: &mut (impl NativePort + ?Sized),
    input: wire::ListInput,
) -> Result<wire::ListResult, IndicatorRefusal> {
    let saved = host.saved(&input.target)?;
    wire::capture(input, saved).map_err(IndicatorRefusal::Rejected)
}

/// Validate and apply one native edit.
///
/// # Errors
///
/// The edit is refused, by the request schema or the owner.
pub fn edit(
    host: &mut (impl NativePort + ?Sized),
    input: wire::EditInput,
) -> Result<wire::EditResult, IndicatorRefusal> {
    let slot = input.operation.slot();
    let saved = host.saved(&input.target)?;
    let selected = saved
        .into_iter()
        .filter(|(id, _, _)| Some(*id) == slot)
        .collect();
    let state = wire::capture(
        wire::ListInput {
            target: input.target.clone(),
            offset: 0,
            limit: 1,
        },
        selected,
    )
    .map_err(IndicatorRefusal::Rejected)?;
    let prepared = wire::prepare(input.operation, state.entries.first(), host.settings_open())
        .map_err(IndicatorRefusal::Rejected)?;
    let removed = matches!(prepared, wire::Prepared::Remove);
    let slot = host.apply(&input.target, slot, prepared)?;
    Ok(wire::EditResult {
        target: input.target,
        slot_id: quantick_control::wire::WireU64::new(slot),
        removed,
    })
}

/// Hide, show or remove one saved slot of any kind, native or script, the
/// trader's own included: the `cockpit.indicators` consent covers it.
///
/// # Errors
///
/// The target, the slot or the operation is refused.
pub fn slot_set(
    host: &mut (impl NativePort + ?Sized),
    input: wire::SlotSetInput,
) -> Result<wire::EditResult, IndicatorRefusal> {
    let slot = input.slot_id.get();
    let saved = host.saved(&input.target)?;
    let loaded = saved.iter().find(|(id, ..)| *id == slot).map(|s| s.2);
    let prepared = wire::prepare_slot(input.op, loaded, host.settings_open())
        .map_err(IndicatorRefusal::Rejected)?;
    let removed = matches!(prepared, wire::Prepared::Remove);
    let slot = host.apply(&input.target, Some(slot), prepared)?;
    Ok(wire::EditResult {
        target: input.target,
        slot_id: quantick_control::wire::WireU64::new(slot),
        removed,
    })
}

fn slot_set_request<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input = parse(input)?;
    let result = slot_set(&mut *host.indicators(), input)?;
    journal_answer(
        access,
        actor,
        "indicator",
        wire::SLOT_EVENT,
        Some("indicator_slot"),
        &result,
    )
}

fn edit_request<H: IndicatorControlHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input = parse(input)?;
    let result = edit(&mut *host.indicators(), input)?;
    journal_answer(
        access,
        actor,
        "indicator",
        wire::EVENT,
        Some("native_indicator"),
        &result,
    )
}

fn list_request<H: IndicatorControlHost + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input = parse(input)?;
    let result = list(&mut *host.indicators(), input)?;
    answer(&result)
}

pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "indicator.hidden.toggle",
        title: "Hide an indicator's drawing without removing it",
        reach: "the eye on the legend row, and the indicator picker",
        keys: &[(Source::ToolbarAction, "ToggleIndicatorHidden")],
        mapping: Mapping::Capabilities(&[wire::SLOT_SET_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "indicator.native.add",
        title: "Add a native indicator from the catalog",
        reach: "toolbar indicator picker",
        keys: &[(Source::ToolbarAction, "AddNative")],
        mapping: Mapping::Capabilities(&[wire::EDIT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "indicator.native.remove",
        title: "Remove a native indicator",
        reach: "the legend row's close, and the indicator picker",
        keys: &[(
            Source::Authored,
            "the legend row close, which the toolbar enum sees only as `RemoveIndicator`",
        )],
        mapping: Mapping::Capabilities(&[wire::EDIT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "indicator.script.remove",
        title: "Remove a script indicator",
        reach: "the legend row's close, and the indicator picker",
        keys: &[(Source::ToolbarAction, "RemoveIndicator")],
        mapping: Mapping::Capabilities(&[wire::SLOT_SET_CAPABILITY_ID, "indicator.script.detach"]),
    },
];

#[cfg(test)]
#[path = "native_indicator_tests.rs"]
mod tests;
