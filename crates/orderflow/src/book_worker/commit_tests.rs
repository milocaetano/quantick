//! What a config change commits, and how the capture-bucket mirror follows the engine, a staged
//! change and the feed's answer to it.

use rust_decimal::Decimal;

use super::commit::{CaptureGrouping, ConfigCommit, GroupingStep};
use crate::HeatmapConfig;

/// One write to a config, a table row's change.
type Edit = fn(&mut HeatmapConfig);

fn config(recording: bool) -> HeatmapConfig {
    let mut config = HeatmapConfig {
        enabled: recording,
        price_grouping: Decimal::ONE,
        ..Default::default()
    };
    config.live_lane.enabled = true;
    config.live_lane.native_tape = true;
    config.volume_dots.enabled = true;
    config
}

fn commit(before: &HeatmapConfig, edit: impl FnOnce(&mut HeatmapConfig)) -> Option<ConfigCommit> {
    let mut after = before.clone();
    edit(&mut after);
    ConfigCommit::between(before, &after)
}

/// A mirror at a bucket of one whose config holds it too.
fn mirror() -> (CaptureGrouping, HeatmapConfig) {
    (CaptureGrouping::new(Decimal::ONE), config(true))
}

#[test]
fn an_unchanged_config_commits_nothing() {
    assert_eq!(commit(&config(true), |_| {}), None);
}

#[test]
fn a_bucket_change_on_a_recording_book_is_staged_with_the_previous_bucket() {
    let commit = commit(&config(true), |c| c.price_grouping = Decimal::TEN).unwrap();
    assert_eq!(
        commit.grouping,
        GroupingStep::Staged {
            previous: Decimal::ONE
        }
    );
}

#[test]
fn a_bucket_change_with_capture_off_applies_now() {
    let commit = commit(&config(false), |c| c.price_grouping = Decimal::TEN).unwrap();
    assert_eq!(commit.grouping, GroupingStep::Now(Decimal::TEN));

    let (mut grouping, mut config) = mirror();
    grouping.take(commit.grouping);
    config.price_grouping = Decimal::TWO;
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(
        config.price_grouping,
        Decimal::TWO,
        "a bucket applied now is the seen one"
    );
}

#[test]
fn only_a_change_of_what_a_bubble_holds_restarts_the_tape() {
    let rows: [(&str, Edit, bool); 5] = [
        (
            "aggression budget",
            |c| c.max_aggression_primitives /= 2,
            true,
        ),
        ("fill opacity", |c| c.bubbles.opacity /= 2.0, false),
        ("native tape off", |c| c.live_lane.native_tape = false, true),
        ("volume dots off", |c| c.volume_dots.enabled = false, true),
        ("lane width", |c| c.live_lane.width_share *= 0.5, false),
    ];
    for (row, edit, restarts) in rows {
        let commit = commit(&config(true), edit).unwrap();
        assert_eq!(commit.restarts_tape, restarts, "{row}");
        assert_eq!(commit.grouping, GroupingStep::Kept, "{row}");
    }
}

#[test]
fn a_tape_grouping_change_regroups_the_tape_memory() {
    let rows: [(&str, Edit, bool); 2] = [
        (
            "aggression budget",
            |c| c.max_aggression_primitives /= 2,
            true,
        ),
        ("lane width", |c| c.live_lane.width_share *= 0.5, false),
    ];
    for (row, edit, regroups) in rows {
        let commit = commit(&config(true), edit).unwrap();
        assert_eq!(commit.regroups_tape, regroups, "{row}");
    }
}

#[test]
fn an_engine_base_is_adopted_into_config_and_draft_unless_a_change_is_staged() {
    let (mut grouping, mut config) = mirror();
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(config.price_grouping, Decimal::TEN);
    assert_eq!(grouping.draft(), 10.0);

    let (mut grouping, mut config) = mirror();
    grouping.take(GroupingStep::Staged {
        previous: Decimal::ONE,
    });
    config.price_grouping = Decimal::TWO;
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(
        config.price_grouping,
        Decimal::TWO,
        "the staged change wins"
    );
    assert_eq!(grouping.draft(), 1.0);
}

#[test]
fn the_same_engine_base_is_adopted_once() {
    let (mut grouping, mut config) = mirror();
    grouping.adopt(Decimal::TEN, &mut config);
    config.price_grouping = Decimal::TWO;
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(
        config.price_grouping,
        Decimal::TWO,
        "an unmoved base is no news"
    );
}

#[test]
fn accepting_a_staged_change_records_it_as_seen_and_names_the_bucket() {
    let (mut grouping, mut config) = mirror();
    grouping.take(GroupingStep::Staged {
        previous: Decimal::ONE,
    });
    config.price_grouping = Decimal::TEN;
    assert_eq!(grouping.accept(&config), Some(Decimal::TEN));
    config.price_grouping = Decimal::TWO;
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(
        config.price_grouping,
        Decimal::TWO,
        "the accepted bucket is the seen one"
    );
}

#[test]
fn accepting_with_nothing_staged_asks_for_a_plain_restart() {
    let (mut grouping, config) = mirror();
    assert_eq!(grouping.accept(&config), None);
}

#[test]
fn rejecting_rolls_config_and_draft_back_and_reports_both_buckets() {
    let (mut grouping, mut config) = mirror();
    grouping.take(GroupingStep::Staged {
        previous: Decimal::ONE,
    });
    config.price_grouping = Decimal::TEN;
    grouping.follow(Decimal::TEN);
    assert_eq!(
        grouping.reject(&mut config),
        Some((Decimal::ONE, Decimal::TEN))
    );
    assert_eq!(config.price_grouping, Decimal::ONE);
    assert_eq!(grouping.draft(), 1.0);
    assert_eq!(grouping.reject(&mut config), None, "the stage is spent");
}

#[test]
fn rejecting_with_nothing_staged_changes_nothing() {
    let (mut grouping, mut config) = mirror();
    config.price_grouping = Decimal::TEN;
    let before = (grouping.clone(), config.clone());
    assert_eq!(grouping.reject(&mut config), None);
    assert_eq!((grouping, config), before);
}

#[test]
fn a_forgotten_stage_lets_the_next_engine_base_through() {
    let (mut grouping, mut config) = mirror();
    grouping.take(GroupingStep::Staged {
        previous: Decimal::ONE,
    });
    grouping.forget_staged();
    grouping.adopt(Decimal::TEN, &mut config);
    assert_eq!(config.price_grouping, Decimal::TEN);
}
