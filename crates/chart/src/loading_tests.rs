use super::*;

/// Each wait has its own snapshot word.
#[test]
fn each_task_names_itself_once() {
    let ids = LoadingTask::ALL.map(LoadingTask::id);
    assert_eq!(ids[0], "history");
    assert_eq!(ids[5], "history_rebuild");
    let mut unique = ids.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn counts_overlapping_operations_and_drains_to_zero() {
    let mut tracker = LoadingTracker::new();
    assert!(!tracker.any_active());

    tracker.begin(LoadingTask::History);
    tracker.begin(LoadingTask::History);
    assert_eq!(tracker.count(LoadingTask::History), 2);
    assert!(tracker.is_active(LoadingTask::History));

    tracker.end(LoadingTask::History);
    assert!(
        tracker.is_active(LoadingTask::History),
        "one reply, one load"
    );
    tracker.end(LoadingTask::History);
    assert!(!tracker.any_active());
}

#[test]
fn ending_more_than_began_saturates_at_zero() {
    let mut tracker = LoadingTracker::new();
    tracker.end(LoadingTask::History);
    assert_eq!(tracker.count(LoadingTask::History), 0);
}

#[test]
fn restart_leaves_exactly_one_in_flight() {
    let mut tracker = LoadingTracker::new();
    tracker.begin(LoadingTask::History);
    tracker.begin(LoadingTask::History);
    tracker.begin(LoadingTask::History);
    tracker.restart(LoadingTask::History);
    assert_eq!(tracker.count(LoadingTask::History), 1);
}

#[test]
fn set_active_is_level_triggered() {
    let mut tracker = LoadingTracker::new();
    tracker.set_active(LoadingTask::BookSync, true);
    tracker.set_active(LoadingTask::BookSync, true);
    assert_eq!(tracker.count(LoadingTask::BookSync), 1, "no accumulation");
    tracker.set_active(LoadingTask::BookSync, false);
    assert!(!tracker.is_active(LoadingTask::BookSync));
}

#[test]
fn tasks_are_independent() {
    let mut tracker = LoadingTracker::new();
    tracker.begin(LoadingTask::History);
    tracker.set_active(LoadingTask::ReplaySession, true);
    tracker.end(LoadingTask::History);
    assert!(!tracker.is_active(LoadingTask::History));
    assert!(tracker.is_active(LoadingTask::ReplaySession));
}

#[test]
fn every_task_indexes_its_own_slot_and_has_a_label() {
    for (position, task) in LoadingTask::ALL.into_iter().enumerate() {
        assert_eq!(task.index(), position, "ALL and index() must agree");
        assert!(!task.label().is_empty());
    }
}
