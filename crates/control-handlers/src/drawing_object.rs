//! `annotate.drawing.set` and `annotate.drawings.set_all`: edit a drawing
//! that already exists, or every drawing a pane owns. The store decides each
//! edit ([`quantick_drawings::ObjectEdit`]); this family adds who may rename
//! and journals under `ANNOTATE_MODULE_ID`. The window only lends the
//! addressed pane ([`AddressedPanePort::addressed_pane`]).

use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::annotate::annotation_author;
use crate::call::{answer, parse};
use crate::pane_marks::PaneMarks;
pub use crate::wire::drawing_object::*;
use quantick_control::annotation::ANNOTATE_MODULE_ID;
use quantick_control::error::{ControlError, codes};
use quantick_control::registry::RegistryError;
use quantick_control::wire::ActorContext;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::admission::known_error;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::journal::NewEvent;
use quantick_drawings::{
    DrawingAuthor, DrawingId, DrawingTool, Drawings, EditRefusal, ObjectEdit, PaneEdit,
};
use serde_json::Value;

/// Dock both calls.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: AddressedPanePort<Pane: PaneMarks> + ?Sized,
    A: JournalAccess,
{
    registry.register(
        spec_descriptor::<DrawingObjectInput, DrawingObjectResult>(&DRAWING_OBJECT),
        one,
    )?;
    registry.register(
        spec_descriptor::<PaneDrawingsInput, PaneDrawingsResult>(&PANE_DRAWINGS),
        all,
    )
}

fn one<H: AddressedPanePort<Pane: PaneMarks> + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: DrawingObjectInput = parse(value)?;
    let by = annotation_author(access, actor);
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let result = set(pane.marks(), &input, by.as_ref())?;
    journal(
        access,
        actor,
        DRAWING_OBJECT_EVENT_KIND,
        "drawing_object",
        &result,
    )
}

fn all<H: AddressedPanePort<Pane: PaneMarks> + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: PaneDrawingsInput = parse(value)?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let result = set_all(pane.marks(), &input);
    journal(
        access,
        actor,
        PANE_DRAWINGS_EVENT_KIND,
        "pane_drawings",
        &result,
    )
}

/// Record `result` under `kind`, its payload keyed by `key`, and answer it.
fn journal<A: JournalAccess, R: serde::Serialize>(
    access: &mut A,
    actor: &ActorContext,
    kind: &'static str,
    key: &str,
    result: &R,
) -> Result<Value, ControlError> {
    let value = answer(result)?;
    let payload = serde_json::json!({ key: value });
    access.record_event(NewEvent::by(ANNOTATE_MODULE_ID, kind, actor, payload));
    Ok(value)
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
