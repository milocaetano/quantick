use super::*;
use rust_decimal::Decimal;

/// The live edge as the chart supplies it while the newest bar is on
/// screen: the lane shows the recent bars' typical duration, unzoomed.
fn live(now_ms: i64, closed: &[Bar]) -> Option<LiveEdge> {
    Some(LiveEdge {
        now_ms,
        window_ms: reserved_span_ms(closed),
        reference_ms: reserved_span_ms(closed),
        on_newest_bar: true,
    })
}

fn bar(open_ms: i64, close_ms: i64) -> Bar {
    Bar {
        open_time: open_ms,
        close_time: close_ms,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::ONE,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}

#[test]
fn empty_timeline_has_no_positions() {
    let timeline = BarTimeline::from_bars(0, &[], None, None);
    assert!(timeline.is_empty());
    assert_eq!(timeline.timestamp_range(), None);
    assert_eq!(timeline.locate(1), None);
}

#[test]
fn maps_irregular_wall_time_into_equal_bar_slots() {
    let bars = [bar(100, 110), bar(200, 900), bar(1_000, 1_001)];
    let timeline = BarTimeline::from_bars(10, &bars, None, None);

    let first_mid = timeline.locate(150).unwrap();
    assert_eq!(first_mid.bar_index, 10);
    assert!((first_mid.normalized - (0.5 / 3.0)).abs() < 1e-9);

    let second_mid = timeline.locate(600).unwrap();
    assert_eq!(second_mid.bar_index, 11);
    assert!((second_mid.normalized - (1.5 / 3.0)).abs() < 1e-9);
}

#[test]
fn exact_next_open_selects_next_bar_without_an_x_jump() {
    let bars = [bar(100, 120), bar(200, 220)];
    let timeline = BarTimeline::from_bars(0, &bars, None, None);
    let boundary = timeline.locate(200).unwrap();
    assert_eq!(boundary.bar_index, 1);
    assert_eq!(boundary.fraction, 0.0);
    assert!((boundary.normalized - 0.5).abs() < 1e-9);
}

#[test]
fn partial_uses_live_book_time_as_its_right_edge() {
    let closed = [bar(100, 150)];
    let partial = bar(200, 225);
    let timeline = BarTimeline::from_bars(0, &closed, Some(&partial), live(400, &closed));
    let end = timeline.locate(400).unwrap();
    assert_eq!(end.bar_index, 1);
    assert_eq!(end.fraction, 1.0);
    assert_eq!(end.normalized, 1.0);
}

/// The lane is a window on market time, so the newest print is always at
/// its right edge and an older one is always further left, by exactly how
/// old it is. That is the whole "sliding tape" contract.
#[test]
fn the_lane_is_a_window_ending_at_the_live_edge() {
    // Four closed bars of ten seconds, then a bar that just opened.
    let closed = [
        bar(0, 10_000),
        bar(10_000, 20_000),
        bar(20_000, 30_000),
        bar(30_000, 40_000),
    ];
    let timeline = BarTimeline::from_bars(
        0,
        &closed,
        Some(&bar(40_000, 40_000)),
        live(40_000, &closed),
    );

    // Five bar slots plus the lane; the window is one typical bar wide.
    assert_eq!(timeline.region_count(), 6);
    assert_eq!(timeline.lane_start_ms(), Some(30_000));
    // 40_001 rather than 40_000: an instant-wide forming slot still gets
    // the one-millisecond floor every degenerate slot gets.
    assert_eq!(timeline.timestamp_range(), Some((0, 40_001)));

    let now = timeline.locate(40_000).unwrap();
    assert_eq!(now.fraction, 1.0, "the live edge is the lane's right edge");
    assert_eq!(now.normalized, 1.0);
    // Half a window old, so half a lane to the left — whichever bar it
    // belongs to.
    let older = timeline.locate(35_000).unwrap();
    assert_eq!(older.fraction, 0.5);
    assert!((older.normalized - 5.5 / 6.0).abs() < 1e-9);
    assert_eq!(older.bar_index, 3, "the bar it happened in is still known");
}

/// The reset the sliding tape exists to remove: the same print keeps the
/// same distance from the live edge across a bar close.
#[test]
fn a_bar_closing_does_not_move_what_is_already_on_the_tape() {
    let closed = [bar(0, 10_000), bar(10_000, 20_000)];
    // Same instant, same live edge, but one more bar has closed.
    let forming = BarTimeline::from_bars(
        0,
        &closed,
        Some(&bar(20_000, 25_000)),
        live(25_000, &closed),
    );
    let after_close = BarTimeline::from_bars(
        0,
        &[bar(0, 10_000), bar(10_000, 20_000), bar(20_000, 25_000)],
        Some(&bar(25_000, 25_000)),
        live(25_000, &closed),
    );

    for timestamp in [18_000, 20_000, 22_000, 25_000] {
        let before = forming.locate(timestamp).unwrap();
        let after = after_close.locate(timestamp).unwrap();
        assert_eq!(
            before.fraction, after.fraction,
            "print at {timestamp} jumped inside the lane when the bar closed"
        );
    }
    // The lane itself never empties either: it still ends at the same edge
    // and still reaches the same way back.
    assert_eq!(forming.lane_start_ms(), after_close.lane_start_ms());
}

/// Ageing out of the window is what moves a print off the tape — not its
/// bar closing. It lands in the slot of the bar it happened in.
#[test]
fn a_print_leaves_the_lane_into_the_slot_of_its_own_bar() {
    let closed = [bar(0, 10_000), bar(10_000, 20_000)];
    let timeline = BarTimeline::from_bars(
        0,
        &closed,
        Some(&bar(20_000, 40_000)),
        live(40_000, &closed),
    );
    // A ten-second window ending at 40 s: everything before 30 s has left.
    assert_eq!(timeline.lane_start_ms(), Some(30_000));

    let aged_out = timeline.locate(15_000).unwrap();
    assert_eq!(aged_out.bar_index, 1);
    // Region 1 of 4 (three bars plus the lane), halfway across its slot.
    assert!((aged_out.normalized - 1.5 / 4.0).abs() < 1e-9);

    let on_tape = timeline.locate(35_000).unwrap();
    assert!(on_tape.normalized > 3.0 / 4.0, "still in the lane");
    assert_eq!(on_tape.bar_index, 2);
}

/// The lane is pinned to the chart, not to the visible bars: panning into
/// history keeps the tape running, and the bars that scrolled off the
/// right are simply not drawn — never folded into the last visible one.
#[test]
fn a_slice_panned_into_history_keeps_the_lane_and_drops_the_gap() {
    // Two visible bars ending at 20 s, while the live edge is at 100 s.
    let visible = [bar(0, 10_000), bar(10_000, 20_000)];
    let timeline = BarTimeline::from_bars(
        0,
        &visible,
        None,
        Some(LiveEdge {
            now_ms: 100_000,
            window_ms: 10_000,
            reference_ms: 10_000,
            on_newest_bar: false,
        }),
    );

    assert_eq!(timeline.region_count(), 3, "two bars plus the lane");
    assert_eq!(timeline.lane_start_ms(), Some(90_000));
    // The last visible slot keeps its own end: it is not the newest bar,
    // so nothing stretches it to the live edge.
    assert_eq!(timeline.locate(20_000).unwrap().fraction, 1.0);
    assert_eq!(timeline.locate(20_001), None);
    // Everything between the visible bars and the tape belongs to bars off
    // screen to the right, and is drawn nowhere at all.
    assert_eq!(timeline.locate(50_000), None);
    assert_eq!(timeline.locate_in_slot(50_000), None);
    // The tape itself is unaffected by where the candles are pointed.
    let on_tape = timeline.locate(95_000).unwrap();
    assert!((on_tape.normalized - 2.5 / 3.0).abs() < 1e-9);
    assert_eq!(timeline.live_now_position().unwrap().normalized, 1.0);
}

/// The window is given, not guessed: the zoom lives in the config and the
/// timeline draws exactly the window it was handed.
#[test]
fn the_lane_shows_the_window_it_was_given() {
    let closed = [bar(0, 10_000), bar(10_000, 20_000)];
    for window_ms in [1_000, 5_000, 40_000] {
        let timeline = BarTimeline::from_bars(
            0,
            &closed,
            Some(&bar(20_000, 25_000)),
            Some(LiveEdge {
                now_ms: 25_000,
                window_ms,
                reference_ms: window_ms,
                on_newest_bar: true,
            }),
        );
        assert_eq!(timeline.lane_start_ms(), Some(25_000 - window_ms));
    }
}

#[test]
fn neither_an_outlier_nor_a_burst_can_wreck_the_window() {
    // A session break stretches one bar far beyond the instrument's rhythm:
    // the median ignores it.
    let broken = [
        bar(0, 10_000),
        bar(10_000, 20_000),
        bar(20_000, 300_000),
        bar(300_000, 310_000),
    ];
    assert_eq!(reserved_span_ms(&broken), 10_000);

    // A burst closes tick bars in milliseconds. Following the median down
    // there would leave the tape holding an instant and reading as empty,
    // which is what the floor is for.
    let burst = [bar(0, 5), bar(5, 9), bar(9, 20), bar(20, 26)];
    assert_eq!(reserved_span_ms(&burst), MIN_LANE_SPAN_MS);
    assert_eq!(
        reserved_span_ms(&[]),
        DEFAULT_RESERVE_MS.max(MIN_LANE_SPAN_MS)
    );
}

#[test]
fn a_timeline_without_a_live_edge_has_no_lane() {
    let closed = [bar(0, 100), bar(100, 200)];
    let timeline = BarTimeline::from_bars(0, &closed, Some(&bar(200, 200)), None);
    assert_eq!(timeline.region_count(), 3, "three bars, no lane");
    assert_eq!(timeline.timestamp_range(), Some((0, 201)));
    assert_eq!(timeline.lane_start_ms(), None);
    assert_eq!(timeline.live_now_position(), None);
}

#[test]
fn locate_rejects_and_locate_clamped_clips_outside_values() {
    let bars = [bar(100, 200)];
    let timeline = BarTimeline::from_bars(7, &bars, None, None);
    assert_eq!(timeline.locate(99), None);
    assert_eq!(timeline.locate(201), None);
    assert_eq!(timeline.locate_clamped(0).unwrap().normalized, 0.0);
    assert_eq!(timeline.locate_clamped(999).unwrap().normalized, 1.0);
}

#[test]
fn degenerate_bar_timestamps_still_have_a_finite_slot() {
    let bars = [bar(100, 100)];
    let timeline = BarTimeline::from_bars(0, &bars, None, None);
    assert_eq!(timeline.timestamp_range(), Some((100, 101)));
    let position = timeline.locate(101).unwrap();
    assert!(position.normalized.is_finite());
    assert_eq!(position.normalized, 1.0);
}

/// The native tape's live half is the tape: panning the candles back
/// through history must not drag the seam with them, or every frame
/// rewalks every print between the candles on screen and now. Once the
/// candles end before the tape begins, the seam is at the tape, however
/// far back they are; following the live edge it is unchanged.
#[test]
fn a_native_tape_seam_stays_at_the_tape_however_far_the_candles_pan() {
    // One-second bars from 0 to 100 s; the tape shows the last 10 s.
    let bars: Vec<Bar> = (0..100)
        .map(|second| bar(second * 1_000, second * 1_000 + 900))
        .collect();
    let edge = |on_newest_bar| LiveEdge {
        now_ms: 100_000,
        window_ms: 10_000,
        reference_ms: 1_000,
        on_newest_bar,
    };
    let seam = |first: usize, last: usize, on_newest_bar: bool| {
        BarTimeline::from_bars(first, &bars[first..last], None, Some(edge(on_newest_bar)))
            .with_full_lane_coverage()
            .live_boundary_ms()
    };
    assert_eq!(
        seam(60, 100, true),
        Some(90_000),
        "following live, the bar the tape opens in"
    );
    for (first, last) in [(40, 80), (10, 50), (0, 20)] {
        assert_eq!(
            seam(first, last, false),
            Some(90_000),
            "candles {first}..{last} end before the tape: the seam is the tape's edge"
        );
    }
    assert_eq!(
        seam(60, 95, false),
        Some(90_000),
        "candles that reach into the tape keep the bar it opens in"
    );

    // The native clock moves the tape's edge every frame. The seam sits on
    // the window's own grid instead, so it holds still while the tape
    // rolls and the settled half stays cached between frames, and it
    // never reaches back past the candles on screen.
    let panned = |last: usize, now_ms: i64| {
        let edge = LiveEdge {
            now_ms,
            ..edge(false)
        };
        BarTimeline::from_bars(40, &bars[40..last], None, Some(edge))
            .with_full_lane_coverage()
            .live_boundary_ms()
    };
    // Following live with the tape reaching before every bar on screen,
    // the seam steps on an eighth of the window, never with each frame.
    let reaching = |now_ms: i64| {
        let edge = LiveEdge {
            now_ms,
            window_ms: 40_000,
            ..edge(true)
        };
        BarTimeline::from_bars(90, &bars[90..100], None, Some(edge))
            .with_full_lane_coverage()
            .live_boundary_ms()
    };
    assert_eq!(reaching(100_016), Some(60_000));
    assert_eq!(reaching(104_999), Some(60_000), "still while it rolls");
    assert_eq!(reaching(105_000), Some(65_000), "one step per eighth");
    assert_eq!(panned(80, 100_016), Some(90_000));
    assert_eq!(panned(80, 109_999), Some(90_000), "still while it rolls");
    assert_eq!(panned(80, 110_000), Some(100_000), "one step per window");
    assert_eq!(
        panned(93, 105_500),
        Some(92_900),
        "never back into the candles on screen"
    );
}
