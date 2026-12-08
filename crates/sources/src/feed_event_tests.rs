use super::*;

#[test]
fn missing_ticks_and_unknown_interruptions_have_distinct_saturating_counters() {
    let mt5_gap = FeedContinuity {
        gap: None,
        missing_messages: Some(4),
        non_monotonic: false,
    };
    let mut integrity = FeedIntegrity::default();
    integrity.observe(mt5_gap);
    integrity.observe(FeedContinuity {
        gap: None,
        missing_messages: None,
        non_monotonic: false,
    });
    assert_eq!(
        integrity,
        FeedIntegrity {
            anomalies: 2,
            missing_messages: 4,
            unknown_loss: 1,
            non_monotonic: 0,
            last_refill: None,
        }
    );
    integrity.missing_messages = u64::MAX;
    integrity.observe(mt5_gap);
    assert_eq!(integrity.missing_messages, u64::MAX);
}

/// A Reconnect pressed while the old feed was refilling left `filling` on
/// the report for good: the feed that would have finished it went with its
/// channel. A finished report is a fact about the chart, and survives one.
#[test]
fn a_replaced_feed_drops_an_unfinished_refill_and_keeps_a_finished_one() {
    use config::{BackfillState, TapeBackfill};
    let filling = TapeBackfill {
        from_ms: 1_100,
        to_ms: 90_000,
        state: BackfillState::Filling,
        received: 10,
    };
    let filled = TapeBackfill {
        state: BackfillState::Filled,
        ..filling
    };
    for (row, report, kept) in [("filling", filling, None), ("filled", filled, Some(filled))] {
        let mut integrity = FeedIntegrity {
            last_refill: Some(report),
            ..FeedIntegrity::default()
        };
        integrity.feed_replaced();
        assert_eq!(integrity.last_refill, kept, "{row}");
    }
}

/// A batch at three timestamps, so the split can be read off the result.
fn batch(stamps: &[i64]) -> Vec<Trade> {
    stamps
        .iter()
        .map(|&timestamp_ms| Trade {
            timestamp_ms,
            price: rust_decimal::Decimal::ONE,
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
            agg_id: 0,
        })
        .collect()
}

#[test]
fn a_resumed_session_keeps_only_what_the_chart_has_not_seen() {
    let replayed = batch(&[10, 20, 30, 40]);
    let stamps = |kept: &[Trade]| kept.iter().map(|t| t.timestamp_ms).collect::<Vec<_>>();

    assert_eq!(
        stamps(past_resume_floor(&replayed, 20)),
        vec![30, 40],
        "everything at or before the floor is the window being replayed"
    );
    assert_eq!(
        stamps(past_resume_floor(&replayed, 5)),
        vec![10, 20, 30, 40],
        "a floor older than the batch keeps all of it"
    );
    assert!(
        past_resume_floor(&replayed, 40).is_empty(),
        "a batch entirely inside the overlap contributes nothing"
    );
}

/// The same-millisecond rule, stated in `past_resume_floor`'s own words:
/// a print sharing the floor's millisecond is dropped rather than counted
/// twice into a bar.
#[test]
fn a_print_on_the_floors_own_millisecond_is_overlap() {
    let replayed = batch(&[100, 100, 101]);
    assert_eq!(
        past_resume_floor(&replayed, 100)
            .iter()
            .map(|t| t.timestamp_ms)
            .collect::<Vec<_>>(),
        vec![101]
    );
}

#[test]
fn a_gap_measures_the_silence_and_never_goes_backwards() {
    assert_eq!(
        FeedGap {
            from_ms: 1_000,
            to_ms: 61_000
        }
        .duration_ms(),
        60_000
    );
    assert_eq!(
        FeedGap {
            from_ms: 5_000,
            to_ms: 1_000
        }
        .duration_ms(),
        0,
        "a venue clock that stepped back is not a negative silence"
    );
}

#[test]
fn gap_captions_preserve_exact_millisecond_bounds() {
    for (ms, expected) in [
        (0, "0 ms"),
        (100, "100 ms"),
        (999, "999 ms"),
        (1_000, "1 s"),
        (1_001, "1.001 s"),
        (1_100, "1.100 s"),
        (60_000, "1 min"),
        (60_123, "60.123 s"),
        (3_600_000, "1 h"),
    ] {
        assert_eq!(
            FeedGap {
                from_ms: 0,
                to_ms: ms
            }
            .duration_label(),
            expected
        );
    }
}
