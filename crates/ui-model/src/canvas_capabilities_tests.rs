//! Drop-target capability mapping checks, carried with `target_capability`.

use quantick_control_wire::canvas::{DOCK_CAPABILITY_ID, PARK_CAPABILITY_ID};
use quantick_workspace::canvas::{Corner, DockTarget, DropTarget};

use super::target_capability;

#[test]
fn drop_targets_map_to_dock_or_park_capabilities() {
    let swap = DropTarget::Dock(DockTarget::Swap(0));
    assert_eq!(target_capability(swap), DOCK_CAPABILITY_ID);
    let park = DropTarget::Park(Corner::TopRight);
    assert_eq!(target_capability(park), PARK_CAPABILITY_ID);
}
