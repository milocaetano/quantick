use super::*;

#[test]
fn ids_are_unique() {
    let mut ids: Vec<_> = WINDOWS.iter().map(|window| window.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), WINDOWS.len(), "one row per id");
}

#[test]
fn every_window_names_a_behaviour_of_the_table() {
    use crate::wire::ui_behaviours::UI_BEHAVIOURS;
    for window in WINDOWS {
        assert!(
            (UI_BEHAVIOURS.iter()).any(|known| known.id == window.capability_id),
            "{} names {}",
            window.id,
            window.capability_id
        );
    }
}
