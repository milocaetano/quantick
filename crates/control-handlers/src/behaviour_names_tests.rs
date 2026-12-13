//! Window menu rows and windows name a behaviour of the joined UI table, which
//! only this crate can see: part of the table docks beside its handlers.

use crate::ui_behaviour_matrix::UI_BEHAVIOURS;
use quantick_control_wire::window_menu::ROWS;
use quantick_control_wire::windows::WINDOWS;

#[test]
fn every_window_menu_row_names_a_behaviour_of_the_table() {
    for row in ROWS {
        assert!(
            UI_BEHAVIOURS.iter().any(|known| known.id == row.behaviour),
            "{} names {}",
            row.label,
            row.behaviour
        );
    }
}

#[test]
fn every_window_names_a_behaviour_of_the_table() {
    for window in WINDOWS {
        assert!(
            UI_BEHAVIOURS
                .iter()
                .any(|known| known.id == window.capability_id),
            "{} names {}",
            window.id,
            window.capability_id
        );
    }
}
