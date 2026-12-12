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
    use crate::ui_behaviours::FAMILIES;
    for window in WINDOWS {
        assert!(
            (FAMILIES.iter().flat_map(|rows| rows.iter()))
                .any(|known| known.id == window.capability_id),
            "{} names {}",
            window.id,
            window.capability_id
        );
    }
}
