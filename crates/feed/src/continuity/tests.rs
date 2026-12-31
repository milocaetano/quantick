use super::*;
use quantick_engine::Side;
use quantick_sources::feed_event::{FeedContinuity, FeedGap};
use rust_decimal::Decimal;

fn trade(agg_id: u64, timestamp_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

#[test]
fn mt5_gap_reports_its_missing_ticks_and_only_ordered_bounds() {
    let gap = SeqAnomaly::Gap {
        expected: 2,
        got: 6,
        missing: 4,
    };
    assert_eq!(
        from_mt5(gap, 100, 90),
        FeedContinuity {
            gap: None,
            missing_messages: Some(4),
            non_monotonic: false,
        }
    );
    assert_eq!(
        from_mt5(gap, 100, 100).gap,
        Some(FeedGap {
            from_ms: 100,
            to_ms: 100
        })
    );
    assert_eq!(
        from_mt5(SeqAnomaly::NotMonotonic { last: 6, got: 3 }, 100, 120),
        FeedContinuity {
            gap: None,
            missing_messages: Some(0),
            non_monotonic: true,
        }
    );
}

#[test]
fn mt5_reconnect_labels_unknown_loss_once_before_the_resumed_trade() {
    let mut pending = Some(100);
    let event = mt5_reconnect_gap(&trade(1, 120), &mut pending);
    assert!(matches!(
        event,
        Some(FeedContinuity {
            gap: Some(FeedGap {
                from_ms: 100,
                to_ms: 120
            }),
            missing_messages: None,
            non_monotonic: false,
        })
    ));
    assert_eq!(mt5_reconnect_gap(&trade(2, 121), &mut pending), None);
    assert_eq!(pending, None);
}
