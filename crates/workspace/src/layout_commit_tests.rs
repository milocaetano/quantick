use super::*;
/// A store with a book, at a path no test ever writes to, blocked or not.
fn store(blocked: bool) -> LayoutCommitPolicy {
    LayoutCommitPolicy::new(blocked)
}

#[test]
fn a_change_inside_the_debounce_window_is_not_yet_asked_for() {
    let mut layouts = store(false);
    let changed = Instant::now();
    layouts.mark_changed(changed);
    assert_eq!(
        layouts.take_save(changed + LAYOUTS_SAVE_DEBOUNCE - Duration::from_millis(1)),
        LayoutSave::Wait,
        "a change one millisecond short of the window must not reach the file"
    );
    assert!(
        layouts.is_dirty(),
        "a change the debounce held back is still pending, not consumed"
    );
}

#[test]
fn a_change_that_has_settled_is_asked_for_once() {
    let mut layouts = store(false);
    let changed = Instant::now();
    layouts.mark_changed(changed);
    assert_eq!(
        layouts.take_save(changed + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Write,
        "the window's own edge releases the change"
    );
    assert_eq!(
        layouts.take_save(changed + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Wait,
        "a change that reached the file is not written a second time"
    );
}

#[test]
fn a_blocked_store_never_asks_to_write() {
    let mut layouts = store(true);
    let changed = Instant::now();
    layouts.mark_changed(changed);
    assert_eq!(
        layouts.take_save(changed + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Blocked,
        "a session that could not read the file must not write over it"
    );
    layouts.mark_changed(changed);
    assert_eq!(
        layouts.take_flush(),
        LayoutSave::Blocked,
        "not even the exit flush, which ignores the debounce, may write it"
    );
}

#[test]
fn the_exit_flush_ignores_the_debounce_but_not_the_absence_of_a_change() {
    let mut layouts = store(false);
    assert_eq!(
        layouts.take_flush(),
        LayoutSave::Wait,
        "nothing changed, so exiting writes nothing"
    );
    layouts.mark_changed(Instant::now());
    assert_eq!(
        layouts.take_flush(),
        LayoutSave::Write,
        "a change still inside the window is written on the way out, not lost"
    );
}

#[test]
fn marking_a_change_moves_the_flag_and_the_clock_together() {
    let mut layouts = store(false);
    assert!(!layouts.is_dirty());
    let changed = Instant::now();
    layouts.mark_changed(changed);
    assert!(layouts.is_dirty());
    // The clock is not readable from outside; that it was stamped is
    // proven by the debounce releasing on time rather than never.
    assert_eq!(
        layouts.take_save(changed + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Write,
        "a change recorded without its timestamp would never settle"
    );
}

#[test]
fn settling_a_replaced_book_overrides_what_landing_it_marked() {
    let mut layouts = store(false);
    let now = Instant::now();
    // Putting the book in place seeds panes, and seeding marks changes.
    layouts.mark_changed(now);
    layouts.settle(false, now);
    assert_eq!(
        layouts.take_save(now + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Wait,
        "an import that changed nothing must not write the file back, whatever seeding its panes marked on the way"
    );
    layouts.settle(true, now);
    assert_eq!(
        layouts.take_save(now + LAYOUTS_SAVE_DEBOUNCE),
        LayoutSave::Write,
        "an import that migrated something owes the file a write"
    );
}
