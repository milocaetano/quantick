use super::*;

fn tick(seq: u64, time_ms: i64, deals: Option<u64>) -> Tick {
    tick_in_round(seq, time_ms, deals, None)
}

fn tick_in_round(seq: u64, time_ms: i64, deals: Option<u64>, sent_ms: Option<i64>) -> Tick {
    Tick {
        seq,
        time_ms,
        sent_ms,
        bid: "0".into(),
        ask: "0".into(),
        last: "100".into(),
        volume: 1,
        flags: 1080,
        deals,
    }
}

#[test]
fn one_sample_per_change_on_the_tapes_own_clock() {
    let mut sampler = DealSampler::new(-10_800);
    // Round 1 (sent at 1 500) first carries 2 000 000; the reading is
    // dated at the round's last tick, once round 2 begins.
    assert!(
        sampler
            .observe(&tick_in_round(1, 1_000, Some(2_000_000), Some(1_500)))
            .is_none()
    );
    assert!(
        sampler
            .observe(&tick_in_round(2, 1_005, Some(2_000_000), Some(1_500)))
            .is_none()
    );
    assert!(
        sampler
            .observe(&tick_in_round(3, 1_010, Some(2_000_000), Some(1_500)))
            .is_none()
    );
    let first = sampler.observe(&tick_in_round(4, 1_020, Some(2_000_000), Some(1_520)));
    assert_eq!(
        first,
        Some(DealSample {
            time_ms: 1_010 + 10_800_000,
            session_deals: 2_000_000
        })
    );
    // Round 3 carries a new reading; round 4's first tick dates it.
    assert!(
        sampler
            .observe(&tick_in_round(5, 1_040, Some(2_000_007), Some(1_540)))
            .is_none()
    );
    let next = sampler.observe(&tick_in_round(6, 1_060, Some(2_000_007), Some(1_560)));
    assert_eq!(
        next.map(|s| (s.time_ms, s.session_deals)),
        Some((1_040 + 10_800_000, 2_000_007))
    );
    assert_eq!(sampler.stats.stamped, 6);
    assert_eq!(sampler.stats.samples, 2);
    assert_eq!(sampler.reading(), Some(2_000_007));
}

/// Two rounds inside one millisecond carry two stamps: the second stamp
/// ends the first round, so the first reading is dated at its own last
/// tick and the second is not lost.
#[test]
fn two_rounds_in_one_millisecond_are_two_readings() {
    let mut sampler = DealSampler::new(0);
    assert!(
        sampler
            .observe(&tick_in_round(1, 1_000, Some(5), Some(1_500)))
            .is_none()
    );
    let first = sampler.observe(&tick_in_round(2, 1_010, Some(7), Some(1_500)));
    assert_eq!(
        first.map(|s| (s.time_ms, s.session_deals)),
        Some((1_000, 5))
    );
    let second = sampler.observe(&tick_in_round(3, 1_020, Some(7), Some(1_520)));
    assert_eq!(
        second.map(|s| (s.time_ms, s.session_deals)),
        Some((1_010, 7))
    );
}

/// A heartbeat restating the offset dates the reading it releases under
/// the offset the round's ticks were mapped under, not the new one.
#[test]
fn a_pending_reading_keeps_the_offset_its_ticks_were_mapped_under() {
    let mut sampler = DealSampler::new(0);
    assert!(
        sampler
            .observe(&tick_in_round(1, 10_000, Some(7), Some(1_500)))
            .is_none()
    );
    sampler.set_server_utc_offset_s(3_600);
    let released = sampler.finish();
    assert_eq!(
        released.map(|s| (s.time_ms, s.session_deals)),
        Some((10_000, 7))
    );
}

/// A heartbeat ends the round a reading is waiting on: the reading is
/// emitted then, dated at the round's last tick.
#[test]
fn a_heartbeat_releases_the_pending_reading() {
    let mut sampler = DealSampler::new(0);
    assert!(
        sampler
            .observe(&tick_in_round(1, 1_000, Some(7), Some(1_500)))
            .is_none()
    );
    assert!(
        sampler
            .observe(&tick_in_round(2, 1_010, Some(7), Some(1_500)))
            .is_none()
    );
    let released = sampler.finish();
    assert_eq!(
        released.map(|s| (s.time_ms, s.session_deals)),
        Some((1_010, 7))
    );
    assert!(sampler.finish().is_none(), "nothing left waiting");
}

/// An older bridge stamps no round: a reading is dated at its own tick.
#[test]
fn a_tick_with_no_round_dates_the_reading_at_itself() {
    let mut sampler = DealSampler::new(0);
    let first = sampler.observe(&tick(1, 1_000, Some(5)));
    assert_eq!(first.map(|s| s.time_ms), Some(1_000));
    assert!(sampler.observe(&tick(2, 1_005, Some(5))).is_none());
    let next = sampler.observe(&tick(3, 1_010, Some(6)));
    assert_eq!(next.map(|s| s.time_ms), Some(1_010));
}

#[test]
fn the_offset_follows_the_heartbeat() {
    let mut sampler = DealSampler::new(-10_800);
    sampler.set_server_utc_offset_s(-7_200);
    let sample = sampler.observe(&tick(1, 1_000, Some(5))).unwrap();
    assert_eq!(sample.time_ms, 1_000 + 7_200_000);
}

#[test]
fn an_unstamped_tick_is_neither_a_sample_nor_counted() {
    let mut sampler = DealSampler::new(0);
    assert!(sampler.observe(&tick(1, 1, None)).is_none());
    assert_eq!(sampler.stats, DealSampleStats::default());
    assert_eq!(sampler.reading(), None);
}

#[test]
fn a_lower_reading_is_forwarded_and_counted_as_a_regression() {
    let mut sampler = DealSampler::new(0);
    sampler.observe(&tick(1, 1, Some(5_000_000)));
    let rollover = sampler.observe(&tick(2, 2, Some(3)));
    assert_eq!(rollover.map(|s| s.session_deals), Some(3));
    assert_eq!(sampler.stats.regressions, 1);
}
