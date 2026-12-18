quantick_test_support::scratch!();

#[test]
fn every_window_menu_row_names_a_behaviour_of_the_table() {
    use crate::ui_behaviour_matrix::UI_BEHAVIOURS;
    for row in quantick_control_wire::window_menu::ROWS {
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
    use crate::ui_behaviour_matrix::UI_BEHAVIOURS;
    for window in quantick_control_wire::windows::WINDOWS {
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
