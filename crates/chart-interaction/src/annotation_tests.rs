use super::*;
use crate::quick_range::Owner;

/// Three bars opened at 1000; `clock`: past them a time chart's clock
/// names every slot, otherwise (tick, volume, renko) none does.
struct Fixture {
    clock: bool,
}
const TICKS: Fixture = Fixture { clock: false };
impl Series for Fixture {
    fn context(&self) -> RangeContext {
        RangeContext {
            owner: Owner {
                tab: 1,
                pane: 2,
                layout: Some(3),
            },
            revision: 4,
        }
    }
    fn slots(&self) -> usize {
        3
    }
    fn slot_at_time(&self, _: i64) -> Option<usize> {
        Some(2)
    }
    fn open_time(&self, slot: usize) -> Option<i64> {
        (slot < 3).then_some(1000)
    }
    fn time_at_position(&self, bar: f32) -> Option<i64> {
        let slot = (bar - 0.5).ceil() as usize;
        let clock = self.clock.then(|| 1000 + 60 * slot as i64);
        self.open_time(slot).or(clock)
    }
    fn draft_in_progress(&self) -> bool {
        false
    }
}

fn reference() -> ChartReference {
    ChartReference {
        pane_id: 2,
        revision: 4,
        layout_id: Some(3),
    }
}
fn input() -> InputAnchor {
    InputAnchor {
        bar: Some(0.5),
        price: 100.0,
        time_ms: Some(1000),
    }
}

#[test]
fn every_refusal_reads_as_english_and_coordinate_mistakes_name_a_next_step() {
    use Refusal::*;
    let every = [
        AnchorCount {
            expected: 2,
            actual: 1,
        },
        DraftInProgress,
        InvalidPrice,
        InvalidBar,
        MissingCoordinate,
        NoBars,
        NoCoveringBar,
        StaleReference,
        AnchorMismatch,
    ];
    for refusal in every {
        let name = format!("{refusal:?}");
        let name = name.split([' ', '{']).next().unwrap();
        assert!(
            !refusal.message().contains(name),
            "{name} leaks its Rust name"
        );
    }
    for refusal in [InvalidBar, MissingCoordinate, NoCoveringBar, AnchorMismatch] {
        assert!(refusal.next_step().is_some(), "{refusal:?} names no remedy");
    }
}

#[test]
fn exact_fractional_position_uses_the_series_slot_including_future_space() {
    for (bar, time_ms, expected_slot) in [
        (0.5, Some(1000), Some(0)),
        (0.75, Some(1000), Some(1)),
        (1.75, Some(1000), Some(2)),
        (2.5, Some(1000), Some(2)),
        (2.75, None, None),
    ] {
        let anchor = InputAnchor {
            bar: Some(bar),
            time_ms,
            ..input()
        };
        let result = resolve(&TICKS, &[anchor], Some(reference()), 1).unwrap();
        assert_eq!(result[0].slot, expected_slot, "position {bar}");
        assert_eq!(result[0].point.bar, bar);
        assert_eq!(result[0].point.time_ms, time_ms);
    }
}

#[test]
fn exact_slot_and_legacy_timestamp_are_distinct_declared_modes() {
    let ignored_bar = InputAnchor {
        bar: Some(-1.0),
        ..input()
    };
    assert_eq!(
        resolve(&TICKS, &[ignored_bar], None, 1).unwrap()[0].slot,
        Some(2)
    );
    assert_eq!(
        resolve(&TICKS, &[ignored_bar], Some(reference()), 1),
        Err(Refusal::InvalidBar)
    );
    assert_eq!(
        resolve(&TICKS, &[input()], None, 1).unwrap()[0].slot,
        Some(2)
    );
    assert_eq!(
        resolve(&TICKS, &[input()], Some(reference()), 1).unwrap()[0].slot,
        Some(0)
    );
}

#[test]
fn every_reference_component_and_timestamp_is_checked() {
    for reference in [
        ChartReference {
            pane_id: 99,
            ..reference()
        },
        ChartReference {
            revision: 99,
            ..reference()
        },
        ChartReference {
            layout_id: Some(99),
            ..reference()
        },
    ] {
        assert_eq!(
            resolve(&TICKS, &[input()], Some(reference), 1),
            Err(Refusal::StaleReference)
        );
    }
    assert_eq!(
        resolve(
            &TICKS,
            &[InputAnchor {
                time_ms: Some(999),
                ..input()
            }],
            Some(reference()),
            1
        ),
        Err(Refusal::AnchorMismatch)
    );
}

/// The trader's report: a range dragged past the newest bar of a tick
/// chart carries the time the pane projected there, and placed nothing.
#[test]
fn a_future_bar_keeps_its_slot_whatever_time_a_chart_without_a_clock_was_sent() {
    for (row, series, time_ms, expected) in [
        ("projected time, tick chart", TICKS, Some(5000), Ok(None)),
        (
            "time inside the newest bar, tick chart",
            TICKS,
            Some(1000),
            Err(Refusal::AnchorMismatch),
        ),
        (
            "the clock's time, time chart",
            Fixture { clock: true },
            Some(1480),
            Ok(Some(1480)),
        ),
        (
            "another time, time chart",
            Fixture { clock: true },
            Some(5000),
            Err(Refusal::AnchorMismatch),
        ),
    ] {
        let future = InputAnchor {
            bar: Some(8.25),
            time_ms,
            ..input()
        };
        let result = resolve(&series, &[input(), future], Some(reference()), 2);
        let placed = result.map(|anchors| {
            assert_eq!(anchors[1].point.bar, 8.25, "{row}: the released slot");
            assert_eq!(anchors[1].slot, None, "{row}: no bar holds it yet");
            anchors[1].point.time_ms
        });
        assert_eq!(placed, expected, "{row}");
    }
}

#[test]
fn valid_future_coordinates_remain_future_and_last_invalid_anchor_refuses_all() {
    let future = InputAnchor {
        bar: Some(8.25),
        time_ms: None,
        ..input()
    };
    let result = resolve(&TICKS, &[input(), future], Some(reference()), 2).unwrap();
    assert_eq!(result[1].point.bar, 8.25);
    assert_eq!(result[1].point.time_ms, None);
    assert_eq!(result[1].slot, None);
    assert_eq!(
        resolve(
            &TICKS,
            &[
                input(),
                InputAnchor {
                    price: f64::NAN,
                    ..future
                }
            ],
            Some(reference()),
            2
        ),
        Err(Refusal::InvalidPrice)
    );
}
