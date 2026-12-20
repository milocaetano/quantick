use super::*;

/// A log of `(from_ms, value)` cut whenever the value changes.
fn log(steps: &[(i64, u32)]) -> InForce<(i64, u32)> {
    let mut log = InForce::default();
    for &step in steps {
        log.observe(step, |held| held.1 != step.1);
    }
    log
}

fn values<'a>(steps: impl Iterator<Item = &'a (i64, u32)>) -> Vec<(i64, u32)> {
    steps.copied().collect()
}

#[test]
fn observe_appends_only_what_moved() {
    let log = log(&[(10, 1), (20, 1), (30, 2), (40, 2)]);
    assert_eq!(values(log.steps()), [(10, 1), (30, 2)]);
}

#[test]
fn reads_the_step_in_force() {
    let log = log(&[(10, 1), (30, 2)]);
    for (time_ms, at, at_or_first) in [
        (5, None, Some(1)),
        (10, Some(1), Some(1)),
        (29, Some(1), Some(1)),
        (30, Some(2), Some(2)),
        (99, Some(2), Some(2)),
    ] {
        assert_eq!(log.at(time_ms).map(|s| s.1), at, "at({time_ms})");
        assert_eq!(
            log.at_or_first(time_ms).map(|s| s.1),
            at_or_first,
            "at_or_first({time_ms})"
        );
    }
    assert_eq!(InForce::<(i64, u32)>::default().at_or_first(0), None);
}

#[test]
fn between_starts_at_the_step_holding_then() {
    let log = log(&[(10, 1), (30, 2), (50, 3)]);
    assert_eq!(values(log.between(20, 50)), [(10, 1), (30, 2)]);
    assert_eq!(values(log.between(0, 11)), [(10, 1)]);
    assert_eq!(values(log.between(60, 90)), [(50, 3)]);
}

#[test]
fn prune_keeps_the_step_in_force_at_the_cutoff() {
    let mut log = log(&[(10, 1), (30, 2), (50, 3)]);
    log.prune(30);
    assert_eq!(values(log.steps()), [(30, 2), (50, 3)]);
    log.prune(99);
    assert_eq!(values(log.steps()), [(50, 3)]);
    log.clear();
    assert_eq!(log.steps().count(), 0);
}
