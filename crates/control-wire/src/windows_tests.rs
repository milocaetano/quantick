use super::*;

#[test]
fn ids_are_unique() {
    let mut ids: Vec<_> = WINDOWS.iter().map(|window| window.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), WINDOWS.len(), "one row per id");
}
