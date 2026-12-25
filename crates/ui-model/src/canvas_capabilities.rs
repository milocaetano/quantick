//! Pure mappings from canvas UI choices (`PaneMenuItem`, `DropTarget`,
//! `RemoveAnswer`) to their `quantick_control_wire::canvas` capability
//! identifiers.

use quantick_control_wire::canvas::{
    DOCK_CAPABILITY_ID, FLOAT_CAPABILITY_ID, MAXIMIZE_CAPABILITY_ID, MINIMIZE_CAPABILITY_ID,
    PARK_CAPABILITY_ID, POP_OUT_CAPABILITY_ID, REMOVE_CAPABILITY_ID, RESTORE_CAPABILITY_ID,
    RETURN_CAPABILITY_ID,
};
use quantick_workspace::canvas::{DropTarget, PaneMenuItem, RemoveAnswer};

/// The capability that does what `item` does.
#[must_use]
pub const fn item_capability(item: PaneMenuItem) -> &'static str {
    match item {
        PaneMenuItem::Minimize => MINIMIZE_CAPABILITY_ID,
        PaneMenuItem::Maximize => MAXIMIZE_CAPABILITY_ID,
        PaneMenuItem::Restore => RESTORE_CAPABILITY_ID,
        PaneMenuItem::OpenInNewWindow => POP_OUT_CAPABILITY_ID,
        PaneMenuItem::ReturnToCanvas => RETURN_CAPABILITY_ID,
        PaneMenuItem::Float => FLOAT_CAPABILITY_ID,
        PaneMenuItem::Dock(_) => DOCK_CAPABILITY_ID,
        PaneMenuItem::Remove => REMOVE_CAPABILITY_ID,
    }
}

/// The capability that does what a drop on `target` does.
#[must_use]
pub const fn target_capability(target: DropTarget) -> &'static str {
    match target {
        DropTarget::Park(_) => PARK_CAPABILITY_ID,
        DropTarget::Dock(_) | DropTarget::Float => DOCK_CAPABILITY_ID,
    }
}

/// The capability a dialog answer runs; Cancel runs none.
#[must_use]
pub const fn answer_capability(answer: RemoveAnswer) -> Option<&'static str> {
    match answer {
        RemoveAnswer::MinimizeInstead => Some(MINIMIZE_CAPABILITY_ID),
        RemoveAnswer::Cancel => None,
        RemoveAnswer::Remove => Some(REMOVE_CAPABILITY_ID),
    }
}

#[cfg(test)]
#[path = "canvas_capabilities_tests.rs"]
mod tests;
