use super::*;
use quantick_control_host::authority::COCKPIT_LAYOUT_PERMISSION_ID;

/// Resizing a context pair is a layout call: the cockpit scope alone
/// does not reach it.
#[test]
fn resizing_a_pair_needs_the_layout_scope() {
    assert!(
        RESIZE_PAIR
            .spec
            .permissions
            .contains(&COCKPIT_LAYOUT_PERMISSION_ID)
    );
}
