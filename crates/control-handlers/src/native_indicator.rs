//! Native mutation validation and dispatch over the existing indicator owner.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::{Indicators, NativePort};
use crate::lend::Lend;
use crate::tabs::JournalAccess;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::indicator_host::IndicatorRefusal;
use quantick_control_wire::native_indicator as wire;
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

/// Dock the native indicator edit and list, and the saved slot set.
///
/// # Errors
/// A capability is already docked.
pub fn register<H: Lend<Indicators> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Edit, H, A>(registry)?;
    dock_call::<SlotSet, H, A>(registry)?;
    dock_call::<List, H, A>(registry)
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
    Ok(wire::capture(input, saved)?)
}

/// Validate and apply one native edit. The trader's own hand edits while
/// the settings dialog is open, as the toolbar always did; control waits.
///
/// # Errors
///
/// The edit is refused, by the request schema or the owner.
pub fn edit(
    host: &mut (impl NativePort + ?Sized),
    input: wire::EditInput,
    by_hand: bool,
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
    )?;
    let settings_open = host.settings_open() && !by_hand;
    let prepared = wire::prepare(input.operation, state.entries.first(), settings_open)?;
    let removed = matches!(prepared, wire::Prepared::Remove);
    let slot = host.apply(&input.target, slot, prepared)?;
    Ok(wire::EditResult {
        target: input.target,
        slot_id: quantick_control::wire::WireU64::new(slot),
        removed,
    })
}

/// Hide, show or remove one saved slot of any kind, native or script, the
/// trader's own included: the `cockpit.indicators` consent covers it. The
/// trader's own hand goes through an open settings dialog, as [`edit`]'s does.
///
/// # Errors
///
/// The target, the slot or the operation is refused.
pub fn slot_set(
    host: &mut (impl NativePort + ?Sized),
    input: wire::SlotSetInput,
    by_hand: bool,
) -> Result<wire::EditResult, IndicatorRefusal> {
    let slot = input.slot_id.get();
    let saved = host.saved(&input.target)?;
    let loaded = saved.iter().find(|(id, ..)| *id == slot).map(|s| s.2);
    let prepared = wire::prepare_slot(input.op, loaded, host.settings_open() && !by_hand)?;
    let removed = matches!(prepared, wire::Prepared::Remove);
    let slot = host.apply(&input.target, Some(slot), prepared)?;
    Ok(wire::EditResult {
        target: input.target,
        slot_id: quantick_control::wire::WireU64::new(slot),
        removed,
    })
}

/// Whether the trader's own hand runs the call, not an agent.
fn by_hand<A: JournalAccess>(cx: &CallCx<'_, A>) -> bool {
    cx.actor.actor_kind == quantick_control::envelope::ActorKind::HumanUi
}

/// `indicator.slot.set`: hide, show or remove one saved slot.
pub struct SlotSet;
impl<H: Lend<Indicators> + ?Sized> Call<H> for SlotSet {
    type Input = wire::SlotSetInput;
    type Answer = wire::EditResult;
    const SPEC: CallSpec = CallSpec::journaled(wire::SLOT_SET, wire::SLOT_EVENT);
    fn run<A: JournalAccess>(
        input: wire::SlotSetInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<wire::EditResult, ControlError> {
        Ok(slot_set(&mut *host.lend(), input, by_hand(cx))?)
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "indicator_slot": answer })
    }
}

/// `indicator.native.edit`: one validated native edit.
pub struct Edit;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Edit {
    type Input = wire::EditInput;
    type Answer = wire::EditResult;
    const SPEC: CallSpec = CallSpec::journaled(wire::EDIT, wire::EVENT);
    fn run<A: JournalAccess>(
        input: wire::EditInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<wire::EditResult, ControlError> {
        Ok(edit(&mut *host.lend(), input, by_hand(cx))?)
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "native_indicator": answer })
    }
}

/// `indicator.native.list`: one page of a pane's native indicators.
pub struct List;
impl<H: Lend<Indicators> + ?Sized> Call<H> for List {
    type Input = wire::ListInput;
    type Answer = wire::ListResult;
    const SPEC: CallSpec = CallSpec::traced(wire::LIST);
    fn run<A: JournalAccess>(
        input: wire::ListInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<wire::ListResult, ControlError> {
        Ok(list(&mut *host.lend(), input)?)
    }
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
        mapping: Mapping::Capabilities(&[wire::SLOT_SET_CAPABILITY_ID]),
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
