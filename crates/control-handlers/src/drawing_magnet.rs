//! The OHLC magnet's two calls: the rail's (`annotate.magnet.set`) and one
//! drawing's own (`annotate.drawing_magnet.set`), decided here beside
//! `drawing_scope`, whose call docks with them. The window only lends the
//! rail ([`RailMagnetHost::tool_rail`]) or the addressed pane
//! ([`AddressedPanePort::addressed_pane`]).

use crate::call::{answer, parse};
pub use crate::wire::drawing_magnet::*;
use quantick_control::annotation::ANNOTATE_MODULE_ID;
use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control::wire::{ActorContext, WireU64};
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::journal::NewEvent;
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use serde_json::Value;

use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::drawing_scope;
use crate::lend::WorkspaceLender;
use crate::pane_marks::PaneMarks;
use quantick_control_host::actions::ActionRegistry;

/// The drawing rail's magnet switch, implemented by the tool rail's state.
pub trait RailMagnetPort {
    /// Turn the rail magnet on or off; answers whether it moved.
    fn switch_rail_magnet(&mut self, on: bool) -> bool;
}

/// The door to the window's tool rail, the [`RailMagnetPort`] owner.
pub trait RailMagnetHost {
    /// The rail, borrowed for one call.
    fn tool_rail(&mut self) -> Box<dyn RailMagnetPort + '_>;
}

/// Every window that lends its calls lends the rail: the owner is whatever
/// the lent calls convert into.
impl<H: WorkspaceLender + ?Sized> RailMagnetHost for H
where
    for<'a> H::Calls<'a>: Into<Box<dyn RailMagnetPort + 'a>>,
{
    fn tool_rail(&mut self) -> Box<dyn RailMagnetPort + '_> {
        self.calls().into()
    }
}

/// Lent calls that are themselves the rail convert as they are.
impl<'a, T: RailMagnetPort + 'a> From<T> for Box<dyn RailMagnetPort + 'a> {
    fn from(rail: T) -> Self {
        Box::new(rail)
    }
}

/// Dock the magnet's two calls and `annotate.drawing_scope.set`: the rail's
/// switch, one drawing's own, the switch its context bar flips, and where
/// that drawing shows.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: RailMagnetHost + AddressedPanePort<Pane: PaneMarks> + ?Sized,
    A: JournalAccess,
{
    registry.register(
        spec_descriptor::<DrawingMagnetInput, DrawingMagnetResult>(&RAIL_MAGNET),
        rail,
    )?;
    registry.register(
        spec_descriptor::<ObjectMagnetInput, ObjectMagnetResult>(&OBJECT_MAGNET),
        object,
    )?;
    registry.register(
        spec_descriptor::<drawing_scope::DrawingScopeInput, drawing_scope::DrawingScopeResult>(
            &drawing_scope::DRAWING_SCOPE,
        ),
        scope,
    )
}

/// Record a call's result under `ANNOTATE_MODULE_ID`.
fn journal<'a, A: JournalAccess>(
    access: &'a mut A,
    actor: &'a ActorContext,
) -> impl FnOnce(&'static str, Value) -> WireU64 + 'a {
    |kind, value| access.record_event(NewEvent::by(ANNOTATE_MODULE_ID, kind, actor, value))
}

fn rail<H: RailMagnetHost + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    set_rail(
        input,
        |on| host.tool_rail().switch_rail_magnet(on),
        journal(access, actor),
    )
}

fn object<H: AddressedPanePort<Pane: PaneMarks> + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    set_object(
        input,
        move |tab, pane| Ok(host.addressed_pane(tab, pane)?.marks()),
        journal(access, actor),
    )
}

fn scope<H: AddressedPanePort<Pane: PaneMarks> + ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    drawing_scope::call(
        input,
        move |tab, pane| {
            let pane = host.addressed_pane(tab, pane)?;
            let bars = pane.marks_bars().to_config_string();
            Ok((pane.marks(), bars))
        },
        journal(access, actor),
    )
}

/// The rail's call: `set` flips the rail magnet and answers whether it moved,
/// `journal` records the result under its event kind.
///
/// # Errors
/// Malformed input.
pub fn set_rail<J>(
    input: &Value,
    set: impl FnOnce(bool) -> bool,
    journal: impl FnOnce(&'static str, Value) -> J,
) -> Result<Value, ControlError> {
    let input: DrawingMagnetInput = parse(input)?;
    let result = DrawingMagnetResult {
        enabled: input.enabled,
        changed: set(input.enabled),
    };
    let _ = journal(
        DRAWING_MAGNET_EVENT_KIND,
        serde_json::json!({ "drawing_magnet": result }),
    );
    answer(&result)
}

/// One drawing's call: `pane` finds the named pane's store, `journal` records
/// the result under its event kind. The switch is one undo step.
///
/// # Errors
/// Malformed input, a pane `pane` refuses, an id the store does not hold, and
/// on for a tool that snaps by its own rule.
pub fn set_object<'a, J>(
    input: &Value,
    pane: impl FnOnce(WireU64, WireU64) -> Result<&'a mut Drawings<DrawingTool>, ControlError>,
    journal: impl FnOnce(&'static str, Value) -> J,
) -> Result<Value, ControlError> {
    let input: ObjectMagnetInput = parse(input)?;
    let drawings = pane(input.tab_id, input.pane_id)?;
    let changed = drawings.set_own_magnet(DrawingId(input.drawing_id.get()), input.enabled);
    let result = input.result(changed.map_err(|tool| input.refusal(tool))?);
    let _ = journal(
        OBJECT_MAGNET_EVENT_KIND,
        input.event_payload(result.changed),
    );
    answer(&result)
}

impl ObjectMagnetInput {
    /// The journal event of a flip the trader's hand made on the context bar:
    /// the one the call leaves for a change, by `actor`. The flip itself
    /// landed with the bar's edited copy, so this is its only trace.
    pub fn hand_event(&self, actor: &ActorContext) -> NewEvent {
        NewEvent::by(
            ANNOTATE_MODULE_ID,
            OBJECT_MAGNET_EVENT_KIND,
            actor,
            self.event_payload(true),
        )
    }
}

#[cfg(test)]
#[path = "drawing_magnet_tests.rs"]
mod tests;
