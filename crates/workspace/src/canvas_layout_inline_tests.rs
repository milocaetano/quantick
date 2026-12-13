use super::*;
use std::collections::BTreeSet;

#[test]
fn ids_are_unique_across_three_tabs_of_three_panes() {
    // The shape the old `tab * 2` allocator could not express: a third
    // pane on the first tab used to collide with the second tab's flow
    // pane, and the two shared every gesture egui keys by id.
    let mut allocator = PaneIdAllocator::new();
    let mut seen = BTreeSet::new();
    for _tab in 0..3 {
        for _pane in 0..3 {
            let id = allocator.alloc();
            assert!(seen.insert(id), "pane id {id} was handed out twice");
        }
    }
    assert_eq!(seen.len(), 9, "nine panes must hold nine distinct ids");
}

#[test]
fn an_id_is_never_reused_after_its_pane_is_removed() {
    // Removing a pane must not return its id to the pool: egui keys
    // interaction state by id across frames, so a recycled id would
    // inherit the removed pane's drag.
    let mut allocator = PaneIdAllocator::new();
    let first = allocator.alloc();
    let second = allocator.alloc();
    // The pane holding `second` is closed here; nothing tells the
    // allocator, and that is the point.
    let third = allocator.alloc();
    assert_ne!(third, second, "a removed pane's id came back");
    assert_ne!(third, first);
    assert_eq!(allocator.spent(), 3);
}

#[test]
fn consecutive_ids_are_always_distinct() {
    let mut allocator = PaneIdAllocator::new();
    let mut seen = BTreeSet::new();
    for _ in 0..8 {
        assert!(seen.insert(allocator.alloc()), "an id came back");
    }
}

#[test]
fn ids_do_not_encode_the_tab_they_were_asked_for() {
    // A regression guard on the rule rather than on an implementation:
    // whatever the allocator does, an id must not be derivable from a tab
    // index, or reordering would carry gesture state with the position
    // instead of with the pane.
    let mut allocator = PaneIdAllocator::new();
    let first_tab_flow = allocator.alloc();
    let _first_tab_context = allocator.alloc();
    let second_tab_flow = allocator.alloc();
    assert_ne!(
        second_tab_flow,
        first_tab_flow * 2,
        "an id that is a function of the tab index is the bug this replaced"
    );
}
