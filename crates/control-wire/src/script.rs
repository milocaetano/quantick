//! An indicator written in conversation: load its JavaScript, read the
//! diagnostics as data, attach what loaded, detach it again.
//!
//! An error reaches the caller as data, never only as a rendered string: an
//! agent that has to parse a position back out of prose cannot fix its own
//! script reliably.

use quantick_control::annotation::PaneSideDto;
use quantick_control_host::authority::{
    ANNOTATE_EFFECT_ID, ANNOTATE_PERMISSION_ID, DURABLE, Posture, SCRIPT_MODULE_ID,
    SCRIPT_PERMISSION_ID, Spec,
};

use quantick_control::{
    error::{ControlError, codes},
    registry::IdempotencyPolicy,
    wire::WireU64,
};

use quantick_indicators::javascript::{JsError, JsScript, fix};
use quantick_indicators::script_runtime::{ScriptRuntime, is_javascript, not_javascript};

use schemars::JsonSchema;

use serde::{Deserialize, Serialize};

use serde_json::json;

use crate::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use quantick_control::registry::IdempotencyPolicy::Forbidden;

// The module both script capabilities belong to — the same module the
// indicator scopes will register under, because a capability belongs to the
// module its ID names (contract §5).

pub const ATTACH_CAPABILITY_ID: &str = "indicator.script.attach";

pub const DETACH_CAPABILITY_ID: &str = "indicator.script.detach";

pub const SCRIPT_ATTACHED_EVENT_KIND: &str = "indicator.script.attached";

pub const SCRIPT_DETACHED_EVENT_KIND: &str = "indicator.script.detached";

/// The longest script this capability accepts. An indicator written in a
/// conversation is tens of lines; the bound keeps one call from carrying a
/// library.
pub const SCRIPT_MAX_BYTES: usize = 64 * 1024;

/// The longest display name an attached script may carry.
pub const SCRIPT_NAME_MAX_BYTES: usize = 80;

/// The longest strategy-library file name a `strategy.*` call may give.
pub const STRATEGY_NAME_MAX_BYTES: usize = 128;

/// The indicator-script tier's permissions: what `indicator.script.attach`
/// asks — code an operator puts on the chart, which never touches a
/// position.
pub const SCRIPT_PERMISSIONS: &[&str] = &[ANNOTATE_PERMISSION_ID, SCRIPT_PERMISSION_ID];

/// What an attach takes: the script, its name, and optionally which pane.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachInput {
    /// A `.js` name.
    #[schemars(length(min = 1, max = SCRIPT_NAME_MAX_BYTES))]
    pub name: String,
    /// JavaScript source, as a `.js` file holds it.
    #[schemars(length(min = 1, max = SCRIPT_MAX_BYTES))]
    pub source: String,
}

/// What an attach returns on success: the slot to detach later, and where it
/// went. A failure is an error with the diagnostics in its details, never a
/// success carrying a rendered message.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttachResult {
    pub slot_id: WireU64,
    pub tab_id: WireU64,
    pub pane_side: PaneSideDto,
    pub name: String,
    /// The inputs the script declared, by name, so a caller can see what it
    /// can later bind without reading the source back.
    pub declared_inputs: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetachInput {
    pub slot_id: WireU64,
}

/// The detach, as the toolbar's remove of an operator's overlay invokes it.
pub const DETACH_COMMAND: crate::command::CommandId<DetachInput> =
    crate::command::CommandId::new(DETACH_CAPABILITY_ID);

/// Detach the operator-attached overlay in slot `slot`.
#[must_use]
pub fn detach(slot: u64) -> crate::command::Invoke {
    let input = DetachInput {
        slot_id: WireU64::new(slot),
    };
    crate::command::Invoke::new(DETACH_COMMAND, &input)
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DetachResult {
    pub slot_id: WireU64,
    pub detached: bool,
}

/// One load problem, as data: the stable code, the byte span, the message
/// and the notes — never a rendered line an agent has to parse.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptDiagnostic {
    /// The stable `JS_*` code.
    pub code: String,
    /// First byte of the offending text.
    pub start: u32,
    /// One past the last byte.
    pub end: u32,
    /// 1-based line and column of `start`, so a client can point at it
    /// without counting bytes itself.
    pub line: u32,
    pub column: u32,
    pub message: String,
    pub notes: Vec<String>,
}

/// The indicator-script tier: an annotation that stays, and no retry key,
/// since attaching twice attaches two slots.
pub const SCRIPT: Posture = Posture {
    effect: ANNOTATE_EFFECT_ID,
    idempotency: IdempotencyPolicy::Forbidden,
    ..DURABLE
};

/// What attaching and detaching state about a stale caller.
const SLOT_STALE: Option<&str> = Some(
    "Attaching adds a slot and edits none; detaching names the slot it removes, and a slot that is gone reports that it was not there.",
);

pub const ATTACH: Spec = Spec {
    id: ATTACH_CAPABILITY_ID,
    module: SCRIPT_MODULE_ID,
    title: "Attach a script indicator",
    description: "Loads a JavaScript indicator and attaches it to the focused pane without saving it; script.save keeps one in the library, and script.api answers the contract. A script that does not load is refused with its diagnostics as structured data — code, span, line, column, message and notes. A name that is not .js is refused.",
    permissions: SCRIPT_PERMISSIONS,
    stale_input_safety: SLOT_STALE,
    posture: SCRIPT,
    pagination: None,
};

pub const DETACH: Spec = Spec {
    id: DETACH_CAPABILITY_ID,
    module: SCRIPT_MODULE_ID,
    title: "Detach a script indicator",
    description: "Removes one attached slot, leaving the pane exactly as it was before the matching attach.",
    permissions: SCRIPT_PERMISSIONS,
    stale_input_safety: SLOT_STALE,
    posture: SCRIPT,
    pagination: None,
};

/// Load `source` on `runtime` before anything touches a chart, answering the
/// input names it declares.
///
/// # Errors
///
/// A name that is not `.js`, no `runtime`, or the load's fault as data
/// ([`load_error`]).
pub fn declared_inputs(
    runtime: Option<&'static dyn ScriptRuntime>,
    source: &str,
    name: &str,
) -> Result<Vec<String>, ControlError> {
    if !is_javascript(name) {
        return Err(ControlError::invalid_request(not_javascript(name)));
    }
    let runtime =
        runtime.ok_or_else(|| ControlError::invalid_request("this window runs no JavaScript"))?;
    let loaded = JsScript::load(runtime, source).map_err(|error| load_error(&error, source))?;
    Ok((loaded.declaration().inputs.iter())
        .map(|spec| spec.name().to_owned())
        .collect())
}

/// Why `source` did not load, as data. The engine names a line at most, so
/// the span is that whole line, or the whole source when it names none.
pub fn load_error(error: &JsError, source: &str) -> ControlError {
    let (start, text) = match error.line {
        Some(line) => {
            let start = (source.split_inclusive('\n').take(line.saturating_sub(1)))
                .map(str::len)
                .sum();
            (
                start,
                source.lines().nth(line.saturating_sub(1)).unwrap_or(""),
            )
        }
        None => (0, source),
    };
    let wire = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    let diagnostic = ScriptDiagnostic {
        code: error.code.to_owned(),
        start: wire(start),
        end: wire(start + text.len()),
        line: wire(error.line.unwrap_or(1)),
        column: 1,
        message: error.message.clone(),
        notes: vec![format!("Fix: {}.", fix(error.code))],
    };
    let mut control_error =
        ControlError::known(codes::INVALID_REQUEST, "the script does not load", false);
    control_error.context.details = Some(json!({ "diagnostics": [diagnostic] }));
    control_error.context.next_steps = vec!["Fix the reported line and attach again.".to_owned()];
    control_error
}

/// The owner test that journals an attach and the detach of its slot.
pub const SCRIPT_TEST: &str = "an_agents_script_is_an_operators_and_detaches";
/// How a client reconciles an interrupted script attach or detach.
///
/// `retry_matrix` joins every family's rows into one table; a row belongs
/// here, beside the capability it reconciles.
pub const READBACKS: &[Readback] = &[
    journal(
        "indicator.script.attach",
        Forbidden,
        SCRIPT_ATTACHED_EVENT_KIND,
        "payload.script.slot_id",
        "an event after the pre-call cursor names a new `slot_id`",
        &[SCRIPT_TEST, EVERY_FORBIDDEN_TEST],
    )
    .replays(
        1,
        Expect::Stays,
        r#"{"name": "keyed.js", "source": "indicator(\"agent close\");\nplot(close[0], \"close\");\n"}"#,
    ),
    journal(
        "indicator.script.detach",
        Forbidden,
        SCRIPT_DETACHED_EVENT_KIND,
        "payload.script.slot_id",
        "an event after the pre-call cursor names the `slot_id` asked for",
        &[SCRIPT_TEST, EVERY_FORBIDDEN_TEST],
    )
    .replays(1, Expect::Stays, r#"{"slot_id": "1"}"#),
];

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
