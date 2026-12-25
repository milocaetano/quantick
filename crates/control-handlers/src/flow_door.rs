//! A pane's order-flow config, as the tape, heatmap and bubble size calls reach
//! it: the view's own [`ConfigDoor`], or `None` for a pane without a view.
//!
//! Contract: the calls write through the door with the rules
//! `quantick_orderflow` owns, so the pane adds no rule of its own; this module
//! owns the refusal for a pane without an order-flow view.
use quantick_control::error::ControlError;
use quantick_orderflow::{ConfigDoor, HeatmapConfig};
use quantick_session::pane_stack::StackPane;

/// The pane's order-flow view as a config door; `None` when it has none.
pub fn of<P: StackPane<Flow: ConfigDoor> + ?Sized>(pane: &mut P) -> Option<&mut dyn ConfigDoor> {
    Some(pane.core_mut().orderflow.as_mut()?)
}

/// The refusal for a pane without an order-flow view.
#[must_use]
pub fn no_view() -> ControlError {
    ControlError::invalid_request("the requested pane has no order-flow view")
}

/// Run `edit` on the pane's order-flow config through its `door`; answers
/// whether the config changed.
///
/// # Errors
/// [`no_view`] for a pane without an order-flow view.
pub fn edit(
    door: Option<&mut dyn ConfigDoor>,
    mut edit: impl FnMut(&mut HeatmapConfig),
) -> Result<bool, ControlError> {
    Ok(door.ok_or_else(no_view)?.edit_config(&mut edit))
}
