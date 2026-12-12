use super::*;

#[test]
fn lag_is_observation_minus_event_time() {
    assert_eq!(feed_lag_ms(1_000, Some(600)), Some(400));
    assert_eq!(feed_lag_ms(1_000, None), None);
    // Local clock behind the exchange: negative lag, reported honestly.
    assert_eq!(feed_lag_ms(500, Some(600)), Some(-100));
}
