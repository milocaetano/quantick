//! The OHLC magnet's two calls: the rail's (`annotate.magnet.set`) and one
//! drawing's own (`annotate.drawing_magnet.set`), decided here beside
//! `drawing_scope`, whose call docks with them. The window only lends the
//! rail ([`RailMagnetHost::tool_rail`]) or the addressed pane
//! ([`AddressedPanePort::addressed_pane`]).

use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::drawing_scope::{
    DRAWING_SCOPE, DRAWING_SCOPE_EVENT_KIND, DrawingScopeInput, DrawingScopeResult, set_scope,
};
use crate::lend::{Family, Lend};
use crate::pane_marks::PaneMarks;
use quantick_control::error::ControlError;
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::drawing_magnet::{
    DRAWING_MAGNET_EVENT_KIND, DrawingMagnetInput, DrawingMagnetResult, OBJECT_MAGNET,
    OBJECT_MAGNET_EVENT_KIND, ObjectMagnetInput, ObjectMagnetResult, RAIL_MAGNET, RailMagnetPort,
};
use quantick_drawings::DrawingId;
use serde_json::{Value, json};

/// The tool rail's family: every call borrows the window's [`RailMagnetPort`].
pub struct RailMagnet;

impl Family for RailMagnet {
    type Lent<'a> = Box<dyn RailMagnetPort + 'a>;
}

/// Dock the magnet's two calls and `annotate.drawing_scope.set`: the rail's
/// switch, one drawing's own, the switch its context bar flips, and where
/// that drawing shows.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<RailMagnet> + AddressedPanePort<Pane: PaneMarks> + ?Sized,
    A: JournalAccess,
{
    dock_call::<Rail, H, A>(registry)?;
    dock_call::<Object, H, A>(registry)?;
    dock_call::<Scope, H, A>(registry)
}

/// The journal payload of a magnet call: the result, named for its reader.
fn magnet_entry(answer: &Value) -> Value {
    json!({ "drawing_magnet": answer })
}

/// `annotate.magnet.set`: flip the rail magnet and answer whether it moved.
pub struct Rail;
impl<H: Lend<RailMagnet> + ?Sized> Call<H> for Rail {
    type Input = DrawingMagnetInput;
    type Answer = DrawingMagnetResult;
    const SPEC: CallSpec = CallSpec::journaled(RAIL_MAGNET, DRAWING_MAGNET_EVENT_KIND);
    fn run<A: JournalAccess>(
        input: DrawingMagnetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<DrawingMagnetResult, ControlError> {
        Ok(DrawingMagnetResult {
            enabled: input.enabled,
            changed: Lend::<RailMagnet>::lend(host).switch_rail_magnet(input.enabled),
        })
    }
    fn entry(_: Value, answer: &Value) -> Value {
        magnet_entry(answer)
    }
}

/// `annotate.drawing_magnet.set`: one drawing's own magnet, one undo step.
///
/// Refuses an id the named pane does not hold, and on for a tool that snaps
/// by its own rule.
pub struct Object;
impl<H: AddressedPanePort<Pane: PaneMarks> + ?Sized> Call<H> for Object {
    type Input = ObjectMagnetInput;
    type Answer = ObjectMagnetResult;
    const SPEC: CallSpec = CallSpec::journaled(OBJECT_MAGNET, OBJECT_MAGNET_EVENT_KIND);
    fn run<A: JournalAccess>(
        input: ObjectMagnetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ObjectMagnetResult, ControlError> {
        let drawings = host.addressed_pane(input.tab_id, input.pane_id)?.marks();
        let changed = drawings.set_own_magnet(DrawingId(input.drawing_id.get()), input.enabled);
        Ok(input.result(changed.map_err(|tool| input.refusal(tool))?))
    }
    fn entry(_: Value, answer: &Value) -> Value {
        magnet_entry(answer)
    }
}

/// `annotate.drawing_scope.set`: where one drawing shows.
pub struct Scope;
impl<H: AddressedPanePort<Pane: PaneMarks> + ?Sized> Call<H> for Scope {
    type Input = DrawingScopeInput;
    type Answer = DrawingScopeResult;
    const SPEC: CallSpec = CallSpec::journaled(DRAWING_SCOPE, DRAWING_SCOPE_EVENT_KIND);
    fn run<A: JournalAccess>(
        input: DrawingScopeInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<DrawingScopeResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let bars = pane.marks_bars().to_config_string();
        set_scope(pane.marks(), &input, &bars)
    }
    fn entry(_: Value, answer: &Value) -> Value {
        json!({ "drawing_scope": answer })
    }
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "toolrail.magnet.toggle",
        title: "Snap drawing anchors to the candle's open, high, low or close",
        reach: "tool rail magnet button; the rail's More menu on its narrowest stage",
        keys: &[(
            Source::Authored,
            "the rail's magnet button and its More menu entry are widgets, not registry entries",
        )],
        mapping: Mapping::Capabilities(&["annotate.magnet.set"]),
    },
    UiBehaviour {
        id: "drawing.magnet.toggle",
        title: "Snap one drawing to the candle's open, high, low or close, whatever the rail says",
        reach: "the object context bar's magnet button, beside Lock",
        keys: &[(
            Source::Authored,
            "the context bar's magnet button is a widget, not a registry entry",
        )],
        mapping: Mapping::Capabilities(&["annotate.drawing_magnet.set"]),
    },
];

#[cfg(test)]
#[path = "drawing_magnet_tests.rs"]
mod tests;
