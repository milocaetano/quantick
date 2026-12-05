//! The tape calls' one narrow port on a pane: its order-flow config door.
//!
//! Contract: a pane lends its order-flow view as a
//! [`quantick_orderflow::ConfigDoor`], or `None` when it has none. The tape
//! fold, market fold and view calls write through [`edit`] with the rules
//! `quantick_orderflow` owns, so the pane adds no rule of its own; this module
//! owns the refusal for a pane without an order-flow view.
use quantick_control::error::ControlError;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};

/// A pane's order-flow config, as the tape calls reach it.
pub trait FlowConfigPane {
    /// The pane's order-flow view as a config door; `None` when it has none.
    fn flow_door(&mut self) -> Option<&mut dyn ConfigDoor>;
}

/// The refusal for a pane without an order-flow view.
#[must_use]
pub fn no_view() -> ControlError {
    ControlError::invalid_request("the requested pane has no order-flow view")
}

/// Run `edit` on the pane's order-flow config through its door; answers
/// whether the config changed.
///
/// # Errors
/// [`no_view`] for a pane without an order-flow view.
pub fn edit<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    mut edit: impl FnMut(&mut HeatmapConfig),
) -> Result<bool, ControlError> {
    let door = pane.flow_door().ok_or_else(no_view)?;
    Ok(door.edit_config(&mut edit))
}
