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
