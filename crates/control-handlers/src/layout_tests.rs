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

/// The strip's snapshot counts what the focused pane shows through the owner,
/// lights the layout it is told to, and counts none of its own.
#[test]
fn the_snapshot_counts_what_the_owner_says_each_layout_shows() {
    let book = LayoutBook::starter(Vec::new());
    let first = book.active_id();
    let rows = layout_tabs(&book, first, |layout| usize::from(layout == first) * 3);
    let row = rows.iter().find(|row| row.layout_id.get() == first.0);
    let row = row.expect("the active layout's row");
    assert!(row.active);
    assert_eq!(row.indicator_count.get(), 3);
}
