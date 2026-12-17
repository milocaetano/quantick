//! Wire identifiers, readbacks and pure capability mappings for the
//! workspace canvas family.
//!
//! Owns the capability identifiers for `canvas.*`, the share precision and seam
//! drag limits, the readback rows, and the total mappings from
//! `quantick_workspace::canvas` menu items, drop targets and remove-dialog
//! answers to capability identifiers.

use quantick_control::registry::IdempotencyPolicy;
use quantick_workspace::canvas::{DropTarget, PaneMenuItem, RemoveAnswer};

use crate::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};

pub const OPEN_WINDOW_MENU_CAPABILITY_ID: &str = "canvas.window_menu.open";
pub const PICK_LAYOUT_CAPABILITY_ID: &str = "canvas.layout.pick";
/// The layout picker as the toolbar draws it: a read, not an action, so it
/// stays out of [`CANVAS_CAPABILITY_IDS`].
pub const LAYOUT_PICKER_CAPABILITY_ID: &str = "canvas.layout.picker";
pub const MINIMIZE_CAPABILITY_ID: &str = "canvas.pane.minimize";
pub const MAXIMIZE_CAPABILITY_ID: &str = "canvas.pane.maximize";
pub const RESTORE_CAPABILITY_ID: &str = "canvas.pane.restore";
pub const REMOVE_CAPABILITY_ID: &str = "canvas.pane.remove";
pub const ADD_WIDGET_CAPABILITY_ID: &str = "canvas.widget.add";
pub const FLOAT_CAPABILITY_ID: &str = "canvas.pane.float";
pub const DOCK_CAPABILITY_ID: &str = "canvas.pane.dock";
pub const PARK_CAPABILITY_ID: &str = "canvas.pane.park";
pub const POP_OUT_CAPABILITY_ID: &str = "canvas.pane.pop_out";
pub const RETURN_CAPABILITY_ID: &str = "canvas.pane.return";
pub const RESIZE_CAPABILITY_ID: &str = "canvas.pane.resize";
pub const SEAM_DRAG_CAPABILITY_ID: &str = "canvas.seam.drag";
/// The longest seam drag a call takes, in points either way.
pub const MAX_SEAM_TRAVEL_PT: u32 = 100_000;

/// Decimal places a pane's share is written and accepted with: the same as
/// `workspace.summary`'s split fraction, so a sent share reads back as sent.
pub const SHARE_DECIMAL_PLACES: u32 = 6;

/// Every canvas capability, in the order the parent feature lists the actions.
pub const CANVAS_CAPABILITY_IDS: &[&str] = &[
    OPEN_WINDOW_MENU_CAPABILITY_ID,
    PICK_LAYOUT_CAPABILITY_ID,
    MINIMIZE_CAPABILITY_ID,
    MAXIMIZE_CAPABILITY_ID,
    RESTORE_CAPABILITY_ID,
    REMOVE_CAPABILITY_ID,
    ADD_WIDGET_CAPABILITY_ID,
    FLOAT_CAPABILITY_ID,
    DOCK_CAPABILITY_ID,
    PARK_CAPABILITY_ID,
    POP_OUT_CAPABILITY_ID,
    RETURN_CAPABILITY_ID,
    RESIZE_CAPABILITY_ID,
    SEAM_DRAG_CAPABILITY_ID,
];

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

/// How a client reconciles an interrupted canvas call: the window menu reads
/// back as the list door's scene control, every canvas edit as the tab's
/// `canvas` in the workspace summary.
pub const READBACKS: &[Readback] = &[
    snapshot(
        OPEN_WINDOW_MENU_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "the toolbar.window_menu control is listed and selected",
        &[EVERY_OPTIONAL_TEST],
    )
    .replays(1, Expect::Moves, "{}"),
    edit(
        PICK_LAYOUT_CAPABILITY_ID,
        "the tab's canvas names the picked preset",
    )
    .replays_stateful(),
    edit(MINIMIZE_CAPABILITY_ID, "the pane reads minimized").replays_stateful(),
    edit(MAXIMIZE_CAPABILITY_ID, "the pane reads maximized").replays_stateful(),
    edit(RESTORE_CAPABILITY_ID, "the pane reads docked").replays_stateful(),
    edit(REMOVE_CAPABILITY_ID, "the pane is no longer listed").replays_stateful(),
    edit(ADD_WIDGET_CAPABILITY_ID, "a new floating pane is listed").replays_stateful(),
    edit(FLOAT_CAPABILITY_ID, "the pane reads floating").replays_stateful(),
    edit(DOCK_CAPABILITY_ID, "the pane reads docked").replays_stateful(),
    edit(
        PARK_CAPABILITY_ID,
        "the pane still reads floating; its place moved",
    )
    .replays_stateful(),
    edit(POP_OUT_CAPABILITY_ID, "the pane reads os_window").replays_stateful(),
    edit(RETURN_CAPABILITY_ID, "the pane reads floating").replays_stateful(),
    edit(
        RESIZE_CAPABILITY_ID,
        "the pane's width_share or height_share reads the applied share",
    )
    .replays_stateful(),
    edit(
        SEAM_DRAG_CAPABILITY_ID,
        "the folded side reads railed, or the reopened side no longer does",
    )
    .replays_stateful(),
];

const fn edit(capability: &'static str, applied: &'static str) -> Readback {
    snapshot(
        capability,
        IdempotencyPolicy::Optional,
        crate::workspace::SCOPE_ID,
        "tabs[].canvas",
        applied,
        &[EVERY_OPTIONAL_TEST],
    )
}
