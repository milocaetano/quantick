use quantick_plugin_protocol::{Decimal, PluginTradeSide};

use super::*;

fn trade(agg_id: u64, timestamp_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
    }
}

fn gap(from_ms: i64, to_ms: i64, missing: u64) -> Option<Gap> {
    Some(Gap {
        from_ms,
        to_ms,
        missing,
        non_monotonic: false,
    })
}

#[test]
fn a_hole_is_labelled_once_and_the_first_print_invents_none() {
    let mut tracker = Continuity::default();
    assert_eq!(tracker.observe(&trade(10, 100)), None);
    assert_eq!(tracker.observe(&trade(14, 100)), gap(100, 100, 3));
    assert_eq!(tracker.observe(&trade(15, 100)), None);
}

#[test]
fn a_late_reorder_cannot_move_the_next_gap_backwards() {
    let mut tracker = Continuity::default();
    tracker.observe(&trade(100, 1_000));
    let late = tracker.observe(&trade(90, 500)).expect("out of order");
    assert!(late.non_monotonic);
    assert_eq!(late.missing, 0);
    assert_eq!(tracker.observe(&trade(102, 1_020)), gap(1_000, 1_020, 1));
}
