//! An indicator written in conversation: compile Quantick Pine, read the
//! diagnostics as data, attach what compiled, detach it again.
//!
//! This is the closed loop the plan calls the highest-value capability on its
//! list (§PR 5b), and it is cheap because both halves already exist:
//! `quantick_pine::compile` returns `Vec<PineError>` with a stable code, a
//! byte span, a message and notes, and the indicator host is headless. What
//! this module adds is refusing to render them into a string first — an agent
//! that has to parse "line 4, column 12: …" back out of prose cannot fix its
//! own script reliably, and a rendered error is exactly the pixels-instead-of-
//! data failure the control plane exists to end.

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

use schemars::JsonSchema;

use serde::{Deserialize, Serialize};

use serde_json::json;

use crate::readback::{EVERY_FORBIDDEN_TEST, Expect, Readback, journal};
use quantick_control::registry::IdempotencyPolicy::Forbidden;
use quantick_control_host::admission::known_error;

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
    #[schemars(length(min = 1, max = SCRIPT_NAME_MAX_BYTES))]
    pub name: String,
    /// Quantick Pine source, exactly as a `.pine` file would hold it.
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

/// One compile problem, as data: the stable code, the byte span, the message
/// and the notes — never a rendered line an agent has to parse.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScriptDiagnostic {
    /// The stable `pine.*` code.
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
    description: "Imports a TradingView indicator: compiles Quantick Pine and attaches the indicator it produces to the focused pane. A script that does not compile is refused with its diagnostics as structured data — code, span, line, column, message and notes — never as a rendered string. A .js name is refused: write JavaScript with script.api, script.check and script.save.",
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

/// Compile `source` before anything touches a chart, answering the input
/// names it declares; a script that cannot run is refused with every
/// problem as data ([`compile_error`]).
///
/// # Errors
///
/// The compile refusal, its diagnostics in the details.
pub fn declared_inputs(source: &str, name: &str) -> Result<Vec<String>, ControlError> {
    let compiled =
        quantick_pine::compile(source, name).map_err(|errors| compile_error(&errors, source))?;
    Ok(compiled
        .inputs
        .iter()
        .map(|spec| spec.name().to_owned())
        .collect())
}

/// The script editor's check of an edited buffer: the inputs it declares, or
/// its first errors rendered as text. MCP and the window validate through this
/// one entry, so the editor never links the compiler itself.
pub use quantick_pine::validate as validate_script;

/// Every compile problem, as data, on one refusal.
pub fn compile_error(errors: &[quantick_pine::PineError], source: &str) -> ControlError {
    let diagnostics = errors
        .iter()
        .map(|error| {
            // Pine floors an interior byte offset to a character boundary.
            let (line, column) = error.span.line_col(source);
            ScriptDiagnostic {
                code: error.code.as_str().to_owned(),
                start: u32::try_from(error.span.start).unwrap_or(u32::MAX),
                end: u32::try_from(error.span.end).unwrap_or(u32::MAX),
                line: u32::try_from(line).unwrap_or(u32::MAX),
                column: u32::try_from(column).unwrap_or(u32::MAX),
                message: error.message.clone(),
                notes: error.notes.clone(),
            }
        })
        .collect::<Vec<_>>();
    let mut control_error =
        known_error(codes::INVALID_REQUEST, "the script does not compile", false);
    control_error.context.details = Some(json!({ "diagnostics": diagnostics }));
    control_error.context.next_steps = vec!["Fix the reported spans and attach again.".to_owned()];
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
        r#"{"name": "keyed", "source": "//@version=5\nindicator(\"agent ema\")\nplot(close)\n"}"#,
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
