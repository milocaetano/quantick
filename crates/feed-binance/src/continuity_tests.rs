use super::*;
use quantick_engine::Side;
use rust_decimal::Decimal;

fn trade(agg_id: u64, ts: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: ts,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

#[test]
fn contiguous_ids_have_no_anomaly() {
    let mut t = ContinuityTracker::new();
    assert!(t.observe(&trade(1, 10)).is_empty());
    assert!(t.observe(&trade(2, 20)).is_empty());
    assert!(t.observe(&trade(3, 30)).is_empty());
}

#[test]
fn detects_a_gap() {
    let mut t = ContinuityTracker::new();
    t.observe(&trade(1, 10));
    let a = t.observe(&trade(5, 20));
    assert_eq!(
        a,
        vec![Anomaly::Gap {
            expected_agg_id: 2,
            got_agg_id: 5,
            missing: 3
        }]
    );
}

#[test]
fn detects_duplicate_and_out_of_order() {
    let mut t = ContinuityTracker::new();
    t.observe(&trade(10, 100));
    assert_eq!(
        t.observe(&trade(10, 100)),
        vec![Anomaly::Duplicate { agg_id: 10 }]
    );
    // A lower id after 10 is out of order (and its earlier timestamp is
    // flagged too).
    let a = t.observe(&trade(7, 90));
    assert!(a.contains(&Anomaly::OutOfOrder {
        last_agg_id: 10,
        got_agg_id: 7
    }));
    assert!(a.contains(&Anomaly::BackwardsTimestamp {
        last_ms: 100,
        got_ms: 90
    }));
}

#[test]
fn a_reorder_does_not_fabricate_a_later_gap() {
    // 1, 3 (gap of 2), then 2 (out of order). The next contiguous id after
    // the highest (3) is 4 — arriving 4 must be clean, not a phantom gap.
    let mut t = ContinuityTracker::new();
    t.observe(&trade(1, 10));
    t.observe(&trade(3, 30)); // gap
    t.observe(&trade(2, 20)); // out of order + backwards ts
    assert!(
        t.observe(&trade(4, 40)).is_empty(),
        "4 follows the highest (3) contiguously"
    );
}
