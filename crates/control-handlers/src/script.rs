//! An indicator written in conversation: compile Quantick Pine, read the
//! diagnostics as data, attach what compiled, detach it again.
//!
//! `quantick_pine::compile` returns `Vec<PineError>` with a stable code, a
//! byte span, a message and notes, and the indicator host is headless. This
//! family refuses to render them into a string first: an agent that has to
//! parse "line 4, column 12: …" back out of prose cannot fix its own script
//! reliably.
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::indicator_host::Indicators;
use crate::lend::Lend;
use crate::tabs::JournalAccess;
use quantick_control::{
    envelope::{ActorContext, ActorKind},
    error::ControlError,
    registry::RegistryError,
    wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::{authority::SCRIPT_MODULE_ID, journal::NewEvent};
use quantick_control_wire::script::{
    ATTACH, AttachInput, AttachResult, DETACH, DetachInput, DetachResult,
    SCRIPT_ATTACHED_EVENT_KIND, SCRIPT_DETACHED_EVENT_KIND, declared_inputs,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

/// Dock the script attach and detach.
///
/// # Errors
/// A capability is already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Indicators> + ?Sized,
    A: JournalAccess,
{
    dock_call::<Attach, H, A>(registry)?;
    dock_call::<Detach, H, A>(registry)
}

/// `indicator.script.attach`: compile, then attach what compiled.
pub struct Attach;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Attach {
    type Input = AttachInput;
    type Answer = AttachResult;
    const SPEC: CallSpec = CallSpec::journaled(ATTACH, SCRIPT_ATTACHED_EVENT_KIND);
    fn run<A: JournalAccess>(
        input: AttachInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<AttachResult, ControlError> {
        // Compile before touching the chart: the diagnostics are the point of
        // this capability, and a script that cannot run never becomes a slot the
        // trader has to clean up.
        if quantick_indicators::script_runtime::is_javascript(&input.name) {
            return Err(crate::invalid(JS_ATTACH));
        }
        let declared_inputs = declared_inputs(&input.source, &input.name)?;
        // Attached *by an operator* when it was not the trader's own hand, which
        // is what the detach then checks before it removes anything. A rerun asks
        // the recorded run whose hand it was, exactly as an annotation does:
        // replaying a script the trader attached by hand as automation's would
        // hand this tier a detach on the trader's own indicator.
        let attached_by =
            (cx.access.recorded_actor()).map_or(cx.actor.actor_kind, |(kind, _)| kind);
        let by_operator = attached_by != ActorKind::HumanUi;
        let attached = host
            .lend()
            .attach_script(input.name.clone(), input.source, by_operator);
        Ok(AttachResult {
            slot_id: WireU64::new(attached.slot),
            tab_id: WireU64::new(attached.tab_id),
            pane_side: attached.pane_side,
            name: input.name,
            declared_inputs,
        })
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "script": answer })
    }
}

/// A `.js` name is ours to write, not Pine to import.
const JS_ATTACH: &str = "this call imports Pine indicators; save and attach JavaScript with script.save (role indicator, attach true)";

/// `indicator.script.detach`: detach an operator's slot; journaled only when
/// something was detached.
pub struct Detach;
impl<H: Lend<Indicators> + ?Sized> Call<H> for Detach {
    type Input = DetachInput;
    type Answer = DetachResult;
    const SPEC: CallSpec = CallSpec::traced(DETACH);
    fn run<A: JournalAccess>(
        input: DetachInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DetachResult, ControlError> {
        let detached = host.lend().detach_operator_script(input.slot_id.get())?;
        let result = DetachResult {
            slot_id: input.slot_id,
            detached,
        };
        if detached {
            journal(cx.access, cx.actor, SCRIPT_DETACHED_EVENT_KIND, &result)?;
        }
        Ok(result)
    }
}

fn journal(
    access: &mut impl JournalAccess,
    actor: &ActorContext,
    kind: &str,
    payload: &DetachResult,
) -> Result<(), ControlError> {
    let payload = serde_json::to_value(payload)
        .map_err(|error| ControlError::invalid_request(format!("script event: {error}")))?;
    let payload = json!({ "script": payload });
    JournalAccess::record_event(access, NewEvent::by(SCRIPT_MODULE_ID, kind, actor, payload));
    Ok(())
}

pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "indicator.script.add",
    title: "Load a script from the library",
    reach: "toolbar indicator picker",
    keys: &[(Source::ToolbarAction, "AddScriptIndicator")],
    mapping: Mapping::Capabilities(&["indicator.script.attach"]),
}];

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
