use super::*;

#[test]
#[should_panic(expected = "refill rate")]
fn a_zero_rate_is_refused() {
    TokenBucket::new(1, 0, 1, Instant::now());
}

#[test]
#[should_panic(expected = "refill period")]
fn a_zero_period_is_refused() {
    TokenBucket::new(1, 1, 0, Instant::now());
}

#[test]
fn the_request_rate_has_a_bounded_burst_and_refills() {
    let started = Instant::now();
    let mut limiter = TokenBucket::client_requests(started);
    for _ in 0..CONTROL_CLIENT_BURST {
        assert!(limiter.allow(started));
    }
    assert!(!limiter.allow(started));
    assert!(limiter.allow(started + Duration::from_secs(1)));
}

/// The budget's arithmetic on a clock the test owns: two at once, then
/// one every ten seconds, and the wait it reports between.
#[test]
fn the_notification_budget_refills_one_every_ten_seconds() {
    let started = Instant::now();
    let mut limiter = TokenBucket::notifications(started);
    assert!(limiter.allow(started));
    assert!(limiter.allow(started));
    assert!(!limiter.allow(started));
    assert_eq!(limiter.retry_after(), Duration::from_secs(10));
    assert!(!limiter.allow(started + Duration::from_secs(5)));
    assert_eq!(limiter.retry_after(), Duration::from_secs(5));
    assert!(limiter.allow(started + Duration::from_secs(10)));
    assert_eq!(limiter.retry_after(), Duration::from_secs(10));
}
