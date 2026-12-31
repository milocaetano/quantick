use super::*;

#[test]
fn backoff_grows_and_is_capped() {
    let max = Duration::from_millis(3200);
    let mut b = Backoff::new(Duration::from_millis(100), max, 12345);

    // Attempt 0: capped = 100, delay in [50, 100].
    let d0 = b.next_delay().as_millis() as u64;
    assert!((50..=100).contains(&d0), "d0 = {d0}");

    let mut delays = vec![d0];
    for _ in 0..9 {
        delays.push(b.next_delay().as_millis() as u64);
    }
    for d in &delays {
        assert!(*d <= max.as_millis() as u64, "delay {d} exceeds max");
    }
    // By later attempts the cap (3200) is hit, so delay is in [1600, 3200].
    let late = *delays.last().unwrap();
    assert!((1600..=3200).contains(&late), "late = {late}");
}

#[test]
fn reset_returns_to_the_base_delay() {
    let mut b = Backoff::new(Duration::from_millis(100), Duration::from_secs(30), 7);
    for _ in 0..5 {
        let _ = b.next_delay();
    }
    assert_eq!(b.attempt(), 5);
    b.reset();
    assert_eq!(b.attempt(), 0);
    let d = b.next_delay().as_millis() as u64;
    assert!((50..=100).contains(&d), "post-reset delay = {d}");
}

#[test]
fn jitter_is_deterministic_for_a_given_seed() {
    let seq = |seed| {
        let mut b = Backoff::for_feed(seed);
        (0..8).map(|_| b.next_delay()).collect::<Vec<_>>()
    };
    assert_eq!(seq(42), seq(42), "same seed => same delays");
}
