use super::*;

use quantick_engine::Side;
use rust_decimal::Decimal;

/// Trades one second apart, starting at epoch 10_000 ms.
fn ticks(count: usize) -> Vec<Trade> {
    (0..count)
        .map(|i| Trade {
            agg_id: i as u64 + 1,
            timestamp_ms: 10_000 + i as i64 * 1_000,
            price: Decimal::from(100),
            quantity: Decimal::ONE,
            side: Side::Buy,
        })
        .collect()
}

fn playing(trades: &[Trade], speed: f32) -> Playhead {
    let mut head = Playhead::new(
        trades,
        PlaybackConfig {
            speed,
            ..Default::default()
        },
    );
    head.play();
    head
}

#[test]
fn a_paused_playhead_emits_nothing() {
    let trades = ticks(5);
    let mut head = Playhead::new(&trades, PlaybackConfig::default());
    assert!(head.advance(&trades, 5_000.0).is_empty());
    assert_eq!(head.cursor(), 0);
    assert!(!head.is_playing());
}

#[test]
fn one_times_speed_follows_market_time() {
    let trades = ticks(5);
    let mut head = playing(&trades, 1.0);
    // The playhead starts on the first trade's timestamp, so it is due at once.
    assert_eq!(head.advance(&trades, 0.0).len(), 1);
    assert_eq!(head.advance(&trades, 999.0).len(), 0, "not due yet");
    assert_eq!(
        head.advance(&trades, 1.0).len(),
        1,
        "the next second's print"
    );
    assert_eq!(head.advance(&trades, 2_000.0).len(), 2);
    assert!(!head.is_finished(), "one print still to come");
    assert_eq!(head.advance(&trades, 1_000.0).len(), 1);
    assert!(head.is_finished());
}

#[test]
fn speed_multiplies_market_time_per_real_second() {
    let trades = ticks(51);
    let mut head = playing(&trades, 50.0);
    // One real second at 50× covers 50 s of market time: 51 prints.
    let batch = head.advance(&trades, 1_000.0);
    assert_eq!(batch.len(), 51);
    assert!(head.is_finished());
}

#[test]
fn every_offered_speed_plays_a_session_out() {
    for speed in SPEEDS {
        let trades = ticks(120);
        let mut head = playing(&trades, speed);
        let mut emitted = 0;
        // 120 s of market time, in 16 ms frames, at the speed under test.
        let frames = (120_000.0 / (16.0 * f64::from(speed))).ceil() as usize + 2;
        for _ in 0..frames {
            emitted += head.advance(&trades, 16.0).len();
        }
        assert_eq!(emitted, trades.len(), "speed {speed}×");
        assert!(head.is_finished(), "speed {speed}×");
    }
}

#[test]
fn playback_is_deterministic_for_the_same_deltas() {
    let trades = ticks(200);
    let run = || {
        let mut head = playing(&trades, 10.0);
        let mut batches = Vec::new();
        for step in 0..40 {
            batches.push(head.advance(&trades, f64::from(step % 7) * 8.0));
        }
        (batches, head)
    };
    let (first_batches, first) = run();
    let (second_batches, second) = run();
    assert_eq!(first_batches, second_batches);
    assert_eq!(first, second);
}

#[test]
fn idle_gaps_are_skipped_to_the_next_print() {
    let mut trades = ticks(2);
    // A one-hour hole before the third print.
    trades.push(Trade {
        timestamp_ms: trades[1].timestamp_ms + 3_600_000,
        ..trades[1].clone()
    });
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 0.0); // first print
    head.advance(&trades, 1_000.0); // second print
    let batch = head.advance(&trades, 16.0);
    assert_eq!(batch.len(), 1, "the print after the gap arrives at once");
    assert!(batch.skipped_gap);
    assert_eq!(head.position_ms(), trades[2].timestamp_ms);
}

#[test]
fn gap_skipping_can_be_turned_off() {
    let mut trades = ticks(1);
    trades.push(Trade {
        timestamp_ms: trades[0].timestamp_ms + 3_600_000,
        ..trades[0].clone()
    });
    let mut head = Playhead::new(
        &trades,
        PlaybackConfig {
            speed: 1.0,
            skip_idle_over_ms: None,
            ..Default::default()
        },
    );
    head.play();
    head.advance(&trades, 0.0);
    assert!(
        head.advance(&trades, 16.0).is_empty(),
        "the gap is played out"
    );
}

#[test]
fn a_burst_larger_than_the_cap_is_delivered_across_calls() {
    // 100 prints in the same millisecond.
    let trades: Vec<Trade> = (0..100)
        .map(|i| Trade {
            agg_id: i + 1,
            timestamp_ms: 10_000,
            price: Decimal::from(100),
            quantity: Decimal::ONE,
            side: Side::Buy,
        })
        .collect();
    let mut head = Playhead::new(
        &trades,
        PlaybackConfig {
            speed: 1.0,
            max_batch: 30,
            ..Default::default()
        },
    );
    head.play();
    let mut emitted = 0;
    for _ in 0..4 {
        emitted += head.advance(&trades, 16.0).len();
    }
    assert_eq!(emitted, 100, "no print is skipped by the cap");
    assert!(head.is_finished());
}

#[test]
fn a_zero_batch_cap_cannot_stall_playback() {
    let trades = ticks(5);
    let mut head = Playhead::new(
        &trades,
        PlaybackConfig {
            speed: 1.0,
            max_batch: 0,
            ..Default::default()
        },
    );
    head.play();
    let mut emitted = 0;
    for _ in 0..trades.len() {
        emitted += head.advance(&trades, 1_000.0).len();
    }
    assert_eq!(emitted, trades.len(), "every print is still delivered");
    assert!(head.is_finished());
}

#[test]
fn seeking_forward_hands_back_everything_in_between() {
    let trades = ticks(100);
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 0.0);
    let batch = head.seek_to(&trades, trades[49].timestamp_ms);
    assert_eq!(batch.start, 1);
    assert_eq!(batch.end, 50);
    assert_eq!(head.cursor(), 50);
}

#[test]
fn seeking_backwards_rewinds_the_cursor_and_emits_nothing() {
    let trades = ticks(100);
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 60_000.0);
    assert!(head.cursor() > 50);
    let batch = head.seek_to(&trades, trades[10].timestamp_ms);
    assert!(batch.is_empty());
    assert_eq!(head.cursor(), 11, "restart from here");
}

#[test]
fn seeking_by_fraction_lands_inside_the_session() {
    let trades = ticks(101);
    let mut head = playing(&trades, 1.0);
    head.seek_to_fraction(&trades, 0.5);
    assert_eq!(head.position_ms(), trades[50].timestamp_ms);
    assert!((head.progress() - 0.5).abs() < 0.001);
    head.seek_to_fraction(&trades, 2.0);
    assert_eq!(head.position_ms(), head.end_ms());
    head.seek_to_fraction(&trades, -1.0);
    assert_eq!(head.position_ms(), head.start_ms());
}

#[test]
fn play_at_the_end_starts_the_session_over() {
    let trades = ticks(3);
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 10_000.0);
    assert!(head.is_finished());
    head.play();
    assert!(!head.is_finished());
    assert_eq!(head.cursor(), 0);
    assert_eq!(head.position_ms(), head.start_ms());
}

#[test]
fn speed_changes_do_not_move_the_playhead() {
    let trades = ticks(50);
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 5_000.0);
    let before = (head.position_ms(), head.cursor());
    head.set_speed(20.0);
    assert_eq!((head.position_ms(), head.cursor()), before);
    assert_eq!(head.speed(), 20.0);
}

#[test]
fn speed_is_clamped_to_a_sane_band() {
    let trades = ticks(2);
    let mut head = playing(&trades, 1.0);
    head.set_speed(0.0);
    assert_eq!(head.speed(), MIN_SPEED);
    head.set_speed(f32::INFINITY);
    assert_eq!(head.speed(), MAX_SPEED);
}

#[test]
fn a_backwards_or_broken_delta_never_rewinds() {
    let trades = ticks(10);
    let mut head = playing(&trades, 1.0);
    head.advance(&trades, 0.0);
    let before = head.position_ms();
    for delta in [-1_000.0, f64::NAN, f64::INFINITY] {
        head.advance(&trades, delta);
    }
    assert_eq!(head.position_ms(), before);
    assert_eq!(head.cursor(), 1);
}

#[test]
fn an_empty_session_is_finished_immediately() {
    let trades: Vec<Trade> = Vec::new();
    let mut head = playing(&trades, 1.0);
    assert!(head.is_finished());
    assert!(head.advance(&trades, 1_000.0).is_empty());
    assert_eq!(head.progress(), 1.0);
}

/// A drag previews the time a release will land on, so the two must be one
/// answer — over the rehearsed day, never the day joined in front of it.
#[test]
fn the_previewed_time_is_where_a_seek_lands() {
    let (trades, first) = joined();
    let mut head = Playhead::opening_at(&trades, PlaybackConfig::default(), first);
    let (start, end) = (head.start_ms(), head.end_ms());
    assert_eq!(start, trades[first].timestamp_ms);
    for fraction in [-1.0, 0.0, 0.1, 0.25, 1.0 / 3.0, 0.5, 0.999, 1.0, 2.0] {
        head.seek_to_fraction(&trades, fraction);
        assert_eq!(
            position_at_fraction(start, end, fraction),
            head.position_ms(),
            "at fraction {fraction}"
        );
    }
}

#[test]
fn progress_runs_from_open_to_close() {
    let trades = ticks(11);
    let mut head = playing(&trades, 1.0);
    assert_eq!(head.progress(), 0.0);
    head.advance(&trades, 5_000.0);
    assert!((head.progress() - 0.5).abs() < 0.001);
    head.advance(&trades, 60_000.0);
    assert_eq!(head.progress(), 1.0);
}

/// A session with the day before joined in front of it: 4 prints of
/// yesterday, then 11 of the day being rehearsed.
fn joined() -> (Vec<Trade>, usize) {
    (ticks(15), 4)
}

#[test]
fn a_session_opening_past_a_joined_day_parks_on_its_own_first_print() {
    let (trades, first) = joined();
    let head = Playhead::opening_at(&trades, PlaybackConfig::default(), first);
    assert_eq!(
        head.cursor(),
        first,
        "the joined day is already on the chart"
    );
    assert_eq!(head.first(), first);
    assert_eq!(head.position_ms(), trades[first].timestamp_ms);
    assert_eq!(head.start_ms(), trades[first].timestamp_ms);
    assert_eq!(
        head.total(),
        trades.len(),
        "the whole stream is still there"
    );
    assert!(!head.is_finished());
    assert_eq!(head.progress(), 0.0, "at the open of the day, not half way");
}

#[test]
fn playing_a_joined_session_never_replays_the_day_before() {
    let (trades, first) = joined();
    let mut head = Playhead::opening_at(
        &trades,
        PlaybackConfig {
            speed: 1.0,
            ..Default::default()
        },
        first,
    );
    head.play();
    let batch = head.advance(&trades, 0.0);
    assert_eq!(
        batch.range().start,
        first,
        "the first print released is the day's own"
    );
    let mut emitted = batch.len();
    for _ in 0..12 {
        emitted += head.advance(&trades, 1_000.0).len();
    }
    assert_eq!(emitted, trades.len() - first, "the day, and only the day");
    assert!(head.is_finished());
}

#[test]
fn restarting_a_joined_session_returns_to_the_days_open() {
    let (trades, first) = joined();
    let mut head = Playhead::opening_at(&trades, PlaybackConfig::default(), first);
    head.play();
    head.advance(&trades, 5_000.0);
    head.restart();
    assert_eq!(head.cursor(), first, "not back into yesterday");
    assert_eq!(head.position_ms(), trades[first].timestamp_ms);
    assert_eq!(head.progress(), 0.0);
}

#[test]
fn a_seek_on_a_joined_session_stays_inside_the_day() {
    let (trades, first) = joined();
    let mut head = Playhead::opening_at(&trades, PlaybackConfig::default(), first);
    head.play();
    head.advance(&trades, 60_000.0);
    // Fully back: the earliest a seek may land is the day's own open.
    head.seek_to_fraction(&trades, 0.0);
    assert!(
        head.cursor() > first,
        "the day's first print has been served"
    );
    assert_eq!(head.position_ms(), trades[first].timestamp_ms);
    // And below it, clamped rather than reaching into the joined day.
    head.seek_to(&trades, trades[0].timestamp_ms);
    assert_eq!(head.position_ms(), trades[first].timestamp_ms);
    assert!(head.cursor() > first);
}

#[test]
fn a_joined_day_with_no_session_behind_it_is_finished() {
    let trades = ticks(4);
    let head = Playhead::opening_at(&trades, PlaybackConfig::default(), trades.len());
    assert!(head.is_finished(), "there is no day left to play");
    assert_eq!(head.progress(), 1.0);
}

#[test]
fn a_playhead_with_nothing_joined_is_the_one_that_was_always_there() {
    let trades = ticks(6);
    assert_eq!(
        Playhead::opening_at(&trades, PlaybackConfig::default(), 0),
        Playhead::new(&trades, PlaybackConfig::default())
    );
}

/// A playing head with gap skipping off, so only the clock moves the position.
fn steady(trades: &[Trade], speed: f32) -> Playhead {
    let mut head = Playhead::new(
        trades,
        PlaybackConfig {
            speed,
            skip_idle_over_ms: None,
            ..Default::default()
        },
    );
    head.play();
    head
}

#[test]
fn steps_under_a_millisecond_add_up_instead_of_vanishing() {
    let trades = ticks(5);
    let mut head = steady(&trades, 1.0);
    for _ in 0..100 {
        head.advance(&trades, 0.4);
    }
    assert_eq!(head.position_ms(), 10_040);
}

#[test]
fn a_tenth_speed_keeps_its_fraction_across_frames() {
    let trades = ticks(5);
    let mut head = steady(&trades, 0.1);
    for _ in 0..1_000 {
        head.advance(&trades, 8.5);
    }
    let moved = head.position_ms() - 10_000;
    assert!((849..=851).contains(&moved), "moved {moved} ms");
}

#[test]
fn a_seek_drops_the_carried_fraction() {
    let trades = ticks(5);
    let mut head = steady(&trades, 1.0);
    head.advance(&trades, 0.9);
    head.seek_to(&trades, 11_000);
    head.advance(&trades, 0.2);
    assert_eq!(head.position_ms(), 11_000);
}
