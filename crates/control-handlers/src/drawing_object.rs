//! `annotate.drawing.set` and `annotate.drawings.set_all`: edit a drawing
//! that already exists, or every drawing a pane owns. The store decides each
//! edit ([`quantick_drawings::ObjectEdit`]); this family adds who may rename
//! and journals under `ANNOTATE_MODULE_ID`. The window only lends the
//! addressed pane ([`AddressedPanePort::addressed_pane`]).
//!
//! The whole family is this file: wire shapes, specs, readbacks, the UI rows
//! the manifest row's `ui: BEHAVIOURS` joins into the matrix, and handlers.

use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::annotate::annotation_author;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::pane_marks::PaneMarks;
use quantick_control::annotation::ANNOTATE_MODULE_ID;
use quantick_control::error::{ControlError, codes};
use quantick_control::registry::IdempotencyPolicy::Optional;
use quantick_control::registry::RegistryError;
use quantick_control::wire::WireU64;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::{COCKPIT_PERMISSIONS, DURABLE, Spec};
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal};
use quantick_drawings::{
    DrawingAuthor, DrawingId, DrawingTool, Drawings, EditRefusal, ObjectEdit, PaneEdit,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const DRAWING_OBJECT_CAPABILITY_ID: &str = "annotate.drawing.set";

pub const DRAWING_OBJECT_EVENT_KIND: &str = "annotate.drawing.changed";

pub const PANE_DRAWINGS_CAPABILITY_ID: &str = "annotate.drawings.set_all";

pub const PANE_DRAWINGS_EVENT_KIND: &str = "annotate.drawings.changed";

/// The longest name, in characters, a call may give a drawing.
pub const MAX_DRAWING_NAME_CHARS: usize = 64;

/// What `annotate.drawing.set` does to one drawing.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawingOp {
    /// Name it. Only a drawing this caller placed: the trader's own names
    /// are their words.
    Rename {
        name: String,
    },
    SetLocked {
        locked: bool,
    },
    SetHidden {
        hidden: bool,
    },
    /// Make it the topmost object, painted last and hit first.
    BringToFront,
}

impl DrawingOp {
    /// The action's wire name, which the result and journal carry instead of
    /// the op: a name is never published.
    #[must_use]
    pub const fn action(&self) -> &'static str {
        match self {
            Self::Rename { .. } => "rename",
            Self::SetLocked { .. } => "set_locked",
            Self::SetHidden { .. } => "set_hidden",
            Self::BringToFront => "bring_to_front",
        }
    }
}

/// What `annotate.drawings.set_all` does to every drawing the pane owns.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PaneOp {
    /// Lift the pane's hide-all; each drawing's own eye stays as it is.
    ShowAll,
    /// Unlock every drawing the pane owns.
    UnlockAll,
}

impl PaneOp {
    #[must_use]
    pub const fn action(self) -> &'static str {
        match self {
            Self::ShowAll => "show_all",
            Self::UnlockAll => "unlock_all",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingObjectInput {
    /// The tab holding the drawing, as `analysis.drawings` lists it.
    pub tab_id: WireU64,
    /// The pane holding the drawing on that tab, as `analysis.drawings`
    /// lists it. A drawing id is unique only within its pane.
    pub pane_id: WireU64,
    /// The drawing, by the `drawing_id` `analysis.drawings` lists.
    pub drawing_id: WireU64,
    pub op: DrawingOp,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct DrawingObjectResult {
    pub drawing_id: WireU64,
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The op's `action`.
    pub action: String,
    /// The drawing's lock as it stands after the call.
    pub locked: bool,
    /// The drawing's own eye as it stands after the call.
    pub hidden: bool,
    /// Whether the call moved it; `false` when it already stood there.
    pub changed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaneDrawingsInput {
    /// The tab holding the pane, as `analysis.drawings` lists it.
    pub tab_id: WireU64,
    /// The pane, as `analysis.drawings` lists it.
    pub pane_id: WireU64,
    pub op: PaneOp,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
pub struct PaneDrawingsResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The op's `action`.
    pub action: String,
    /// Whether the call moved anything; `false` when all already stood there.
    pub changed: bool,
}

impl DrawingObjectInput {
    /// The refusal for an id the named pane does not show.
    #[must_use]
    pub fn unknown_drawing(&self) -> ControlError {
        ControlError::invalid_request(format!(
            "pane {} on tab {} holds no drawing with id {}",
            self.pane_id.get(),
            self.tab_id.get(),
            self.drawing_id.get()
        ))
    }
}

/// The refusal for a lock of a drawing another layout lends this pane through
/// "All windows": the unlock-all and lock-all of this pane leave it too.
#[must_use]
pub fn lent_by_another_layout() -> ControlError {
    let mut error = ControlError::invalid_request(
        "this drawing belongs to another layout, which shows it here through All windows; lock it there",
    );
    error.context.details = Some(serde_json::json!({ "reason": "lent_by_another_layout" }));
    error.context.next_steps = vec![
        "Switch to the layout the drawing's `layout_id` names (layout.tab.switch) and lock it there.".to_owned(),
    ];
    error
}

/// `annotate.drawing.set`: one drawing's lock, eye, name or place on top.
pub const DRAWING_OBJECT: Spec = Spec {
    id: DRAWING_OBJECT_CAPABILITY_ID,
    module: ANNOTATE_MODULE_ID,
    title: "Edit one drawing",
    description: "Edits one existing drawing, named by the `tab_id`, `pane_id` and `drawing_id` analysis.drawings lists (a drawing id is unique only within its pane, and a pane lists only what its layout shows). `op.action`: `set_locked` with `locked`, `set_hidden` with `hidden` (its own eye; the pane's hide-all is annotate.drawings.set_all), `bring_to_front` (topmost: painted last, hit first), or `rename` with `name` (trimmed, 1 to 64 characters). Each is one undo step, saved with the workspace; analysis.drawings reads back `locked`, `hidden`, `user_label_present` and the list order, never the name. Rename reaches only a drawing this caller placed (`author` names it): the trader's own is refused with control.permission_denied (`reason` `drawn_by_the_trader`). Refused with control.invalid_request: an id the named pane does not show, a blank or overlong name, and a lock of a drawing another layout lends through All windows (`reason` `lent_by_another_layout`). `changed` is false when the drawing already stood as asked.",
    permissions: COCKPIT_PERMISSIONS,
    stale_input_safety: Some(
        "Every op names the state it wants rather than flipping it; repeating it is harmless and the result reads `changed: false`.",
    ),
    posture: DURABLE,
    pagination: None,
};

/// `annotate.drawings.set_all`: the pane's show all and unlock all.
pub const PANE_DRAWINGS: Spec = Spec {
    id: PANE_DRAWINGS_CAPABILITY_ID,
    module: ANNOTATE_MODULE_ID,
    title: "Show or unlock every drawing on a pane",
    description: "Acts on every drawing of the pane named by the `tab_id` and `pane_id` analysis.drawings lists. `op.action`: `show_all` lifts the pane's hide-all (read back as `layer_hidden`; each drawing's own eye stays), `unlock_all` unlocks every drawing the pane owns (a drawing another layout lends through All windows stays as that layout left it). One undo step, saved with the workspace; `changed` is false when everything already stood as asked.",
    permissions: COCKPIT_PERMISSIONS,
    stale_input_safety: Some(
        "Both ops name the state they want; repeating one is harmless and the result reads `changed: false`.",
    ),
    posture: DURABLE,
    pagination: None,
};

/// How a client reconciles an interrupted edit of drawings.
pub const READBACKS: &[Readback] = &[
    journal(
        DRAWING_OBJECT_CAPABILITY_ID,
        Optional,
        DRAWING_OBJECT_EVENT_KIND,
        "payload.drawing_object.action",
        "an event after the pre-call cursor names the requested `drawing_id` and `action`",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays_stateful(),
    journal(
        PANE_DRAWINGS_CAPABILITY_ID,
        Optional,
        PANE_DRAWINGS_EVENT_KIND,
        "payload.pane_drawings.action",
        "an event after the pre-call cursor names the requested `pane_id` and `action`",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(
        1,
        Expect::Moves,
        r#"{"tab_id": {tab_id}, "pane_id": {pane_id}, "op": {"action": "unlock_all"}}"#,
    ),
];

/// The doors into both calls, joined into the UI behaviour matrix by this
/// family's manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "drawing.rename",
        title: "Rename a drawing",
        reach: "the canvas right-click menu, drawing section",
        keys: &[(
            Source::Authored,
            "the rename box inside the canvas right-click menu",
        )],
        mapping: Mapping::Capabilities(&[DRAWING_OBJECT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "drawing.hide",
        title: "Hide or show one drawing without deleting it",
        reach: "the object context bar, Alt+H, the canvas right-click menu (drawing section and \
                objects submenu), the object manager",
        keys: &[(
            Source::Authored,
            "Alt+H is read per frame by `app/drawing_controller/input.rs`; the Hide and Show \
             buttons on the menu and manager rows are widgets, not hotkey registry entries",
        )],
        mapping: Mapping::Capabilities(&[DRAWING_OBJECT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "drawing.lock",
        title: "Lock or unlock one drawing so a drag cannot move it",
        reach: "the object context bar's Lock button, Alt+L, the canvas right-click menu \
                (drawing section and objects submenu), the object manager",
        keys: &[(
            Source::Authored,
            "Alt+L (`KeyAct::ToggleLock`) is read per frame by `app/drawing_controller/input.rs`; \
             the Lock buttons on the bar, menu and manager rows are widgets, not hotkey registry \
             entries",
        )],
        mapping: Mapping::Capabilities(&[DRAWING_OBJECT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "drawing.bring_to_front",
        title: "Bring one drawing in front of the others",
        reach: "the canvas right-click menu's Front entry, the object manager",
        keys: &[(
            Source::Authored,
            "the Front entry and the manager's row button are widgets, not registry entries",
        )],
        mapping: Mapping::Capabilities(&[DRAWING_OBJECT_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "drawing.show_all",
        title: "Show every drawing on a chart again after hiding them all",
        reach: "the object manager's Show all; the tool rail's Show all drawings",
        keys: &[(
            Source::Authored,
            "a manager button and a rail button that lift the same hide-all",
        )],
        mapping: Mapping::Capabilities(&[PANE_DRAWINGS_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "drawing.unlock_all",
        title: "Unlock every drawing a chart owns",
        reach: "the object manager's Unlock all; the tool rail's Unlock all drawings",
        keys: &[(
            Source::Authored,
            "a manager button and a rail button that clear the same locks",
        )],
        mapping: Mapping::Capabilities(&[PANE_DRAWINGS_CAPABILITY_ID]),
    },
];

/// Dock both calls.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: AddressedPanePort<Pane: PaneMarks> + ?Sized,
    A: JournalAccess,
{
    dock_call::<One, H, A>(registry)?;
    dock_call::<All, H, A>(registry)
}

/// `annotate.drawing.set`: edit one drawing of the addressed pane.
pub struct One;

impl<H: AddressedPanePort<Pane: PaneMarks> + ?Sized> Call<H> for One {
    type Input = DrawingObjectInput;
    type Answer = DrawingObjectResult;
    const SPEC: CallSpec = CallSpec::journaled(DRAWING_OBJECT, DRAWING_OBJECT_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: DrawingObjectInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DrawingObjectResult, ControlError> {
        let by = annotation_author(cx.access, cx.actor);
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        set(pane.marks(), &input, by.as_ref())
    }

    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "drawing_object": answer })
    }
}

/// `annotate.drawings.set_all`: edit every drawing of the addressed pane.
pub struct All;

impl<H: AddressedPanePort<Pane: PaneMarks> + ?Sized> Call<H> for All {
    type Input = PaneDrawingsInput;
    type Answer = PaneDrawingsResult;
    const SPEC: CallSpec = CallSpec::journaled(PANE_DRAWINGS, PANE_DRAWINGS_EVENT_KIND);

    fn run<A: JournalAccess>(
        input: PaneDrawingsInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<PaneDrawingsResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        Ok(set_all(pane.marks(), &input))
    }

    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "pane_drawings": answer })
    }
}

/// Apply `input`'s op to the drawing it names in `drawings`, as one undo
/// step. `by` is the caller when not the trader's hand: it renames only a
/// drawing it placed.
///
/// # Errors
/// An id the store does not show, a blank or overlong name, a rename of a
/// drawing `by` did not place, and a lock of a drawing another layout lends.
pub fn set(
    drawings: &mut Drawings<DrawingTool>,
    input: &DrawingObjectInput,
    by: Option<&DrawingAuthor>,
) -> Result<DrawingObjectResult, ControlError> {
    let id = DrawingId(input.drawing_id.get());
    let edit = match &input.op {
        DrawingOp::Rename { name } => {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_DRAWING_NAME_CHARS {
                return Err(ControlError::invalid_request(format!(
                    "a drawing name holds 1 to {MAX_DRAWING_NAME_CHARS} characters"
                )));
            }
            let drawing = drawings
                .shown_by_id(id)
                .ok_or_else(|| input.unknown_drawing())?;
            if by.is_some() && drawing.author.as_ref() != by {
                return Err(drawn_by_another_hand(drawing.author.is_none()));
            }
            ObjectEdit::Rename(name.to_owned())
        }
        DrawingOp::SetLocked { locked } => ObjectEdit::SetLocked(*locked),
        DrawingOp::SetHidden { hidden } => ObjectEdit::SetHidden(*hidden),
        DrawingOp::BringToFront => ObjectEdit::BringToFront,
    };
    let changed = edit.apply(drawings, id).map_err(|refusal| match refusal {
        EditRefusal::Unknown => input.unknown_drawing(),
        EditRefusal::NotOwned => lent_by_another_layout(),
    })?;
    let after = drawings
        .shown_by_id(id)
        .ok_or_else(|| input.unknown_drawing())?;
    Ok(DrawingObjectResult {
        drawing_id: input.drawing_id,
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        action: input.op.action().to_owned(),
        locked: after.locked,
        hidden: after.hidden,
        changed,
    })
}

/// Apply `input`'s op to every drawing `drawings` owns, as one undo step.
pub fn set_all(
    drawings: &mut Drawings<DrawingTool>,
    input: &PaneDrawingsInput,
) -> PaneDrawingsResult {
    let edit = match input.op {
        PaneOp::ShowAll => PaneEdit::ShowAll,
        PaneOp::UnlockAll => PaneEdit::UnlockAll,
    };
    PaneDrawingsResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        action: input.op.action().to_owned(),
        changed: edit.apply(drawings),
    }
}

/// The refusal for a rename of a drawing the caller did not place: the
/// trader's own (`by_trader`) or another operator's. Its name is that hand's
/// words, so this tier leaves it.
fn drawn_by_another_hand(by_trader: bool) -> ControlError {
    let (reason, whose) = if by_trader {
        ("drawn_by_the_trader", "the trader drew it")
    } else {
        ("placed_by_another_operator", "another operator placed it")
    };
    let mut error = known_error(
        codes::PERMISSION_DENIED,
        format!("{whose}; an operator renames only a drawing it placed"),
        false,
    );
    error.context.details = Some(serde_json::json!({ "reason": reason }));
    error.context.next_steps = vec![
        "Ask the trader to rename it by hand (the canvas right-click menu), or rename a drawing this client placed: analysis.drawings lists each one's `author`.".to_owned(),
    ];
    error
}

#[cfg(test)]
#[path = "drawing_object_tests.rs"]
mod tests;
