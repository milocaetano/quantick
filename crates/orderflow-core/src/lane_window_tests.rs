use crate::history::TapeAge;
use crate::lane_window::*;

/// One duration, one wording. The tape's axis and the menu that sets its
/// window sit a hand's width apart, so "1.5 min" under the tape while the
/// menu reads "1 min 30 s" is two languages for one number.
#[test]
fn the_lane_axis_reads_its_window_in_a_human_unit() {
    assert_eq!(format_window_ms(800), "800 ms");
    assert_eq!(format_window_ms(8_000), "8 s");
    assert_eq!(format_window_ms(90_000), "1 min 30 s");
    assert_eq!(format_window_ms(120_000), "2 min");
    assert_eq!(format_window_ms(-1), "0 ms");
}

/// A window reads what a human would type, and refuses everything else
/// rather than guessing.
#[test]
fn a_window_reads_durations_and_refuses_nonsense() {
    assert_eq!(LaneWindow::parse("auto"), Some(LaneWindow::default()));
    assert_eq!(LaneWindow::parse("  AUTO "), Some(LaneWindow::default()));
    for (typed, ms) in [
        ("15s", 15_000),
        ("90s", 90_000),
        ("1min", 60_000),
        ("2min", 120_000),
        ("2m", 120_000),
        ("1.5min", 90_000),
        ("120000ms", 120_000),
        ("120000", 120_000),
    ] {
        assert_eq!(
            LaneWindow::parse(typed),
            Some(LaneWindow::Fixed { ms }),
            "{typed}"
        );
    }
    for refused in ["", "soon", "2 hours", "-5s", "0", "0s", "NaN", "infs"] {
        assert_eq!(LaneWindow::parse(refused), None, "{refused}");
    }
}

/// An empty tape has two possible meanings and only one of them is
/// "nothing is trading". The axis has to separate them.
///
/// The lane's right edge follows the newer of the book clock and the print
/// clock; only prints draw bubbles. So a book running ahead of the tape
/// puts every bubble left of the edge, and past the whole window puts none
/// of them on the tape — while the prints themselves are still on the
/// chart, in the slot of the bar they happened in. A scalper reading an
/// empty tape as a still market is reading a delivery gap as a fact about
/// the market, which is the expensive kind of wrong.
#[test]
fn the_axis_says_how_old_the_newest_mark_is() {
    let behind = |ms| Some(TapeAge::Behind(ms));
    // Current: nothing to say. Not "0 s behind" — a tape that is on the
    // edge must not carry a caption about being late.
    assert_eq!(lane_lag_label(30_000, None), None);
    // Under the threshold: an ordinary lull, and the axis stays quiet.
    assert_eq!(lane_lag_label(30_000, behind(3_000)), None);
    // Visibly behind, but the newest mark is still on the tape, so the
    // wording points at the mark the reader can find.
    assert_eq!(
        lane_lag_label(30_000, behind(6_000)),
        Some("last print 6 s back".to_owned())
    );
    // Exactly one window behind, the mark sits on the tape's leftmost
    // pixel — still there, so the wording must still point at it. Only
    // past the window does the tape genuinely hold nothing.
    assert_eq!(
        lane_lag_label(30_000, behind(30_000)),
        Some("last print 30 s back".to_owned())
    );
    assert_eq!(
        lane_lag_label(30_000, behind(30_001)),
        Some("no print for 30 s".to_owned())
    );

    // The floor follows the window, because "behind" is relative to what
    // the tape is showing: four seconds is most of a four-second tape and
    // invisible on a two-minute one.
    assert_eq!(
        lane_lag_label(4_000, behind(4_000)),
        Some("last print 4 s back".to_owned())
    );
    assert_eq!(lane_lag_label(120_000, behind(4_000)), None);
    assert_eq!(lane_lag_label(120_000, behind(17_000)), None);
    assert_eq!(
        lane_lag_label(120_000, behind(30_000)),
        Some("last print 30 s back".to_owned())
    );

    // …but never below a second, whatever the share works out to. The
    // tape zooms to MIN_LIVE_LANE_WINDOW_MS, where a sixth is 33 ms — less
    // than the gap between two ordinary prints, so a share-only floor
    // would light the caption permanently on a perfectly current tape.
    assert_eq!(lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(285)), None);
    assert_eq!(lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(900)), None);
    assert_eq!(
        lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, behind(1_500)),
        Some("no print for 1 s".to_owned()),
        "a second and a half of silence on a 200 ms tape is a real hole"
    );

    // Nothing has printed at all. There is no mark to be late, so no
    // window threshold applies and the wording never sends the reader
    // looking for a bubble. This is the state every restart and every
    // symbol switch during a quiet stretch lands in — the chart opened at
    // lunch, which is the report this whole branch came from.
    assert_eq!(
        lane_lag_label(30_000, Some(TapeAge::NothingYet(4_000))),
        Some("no print for 4 s".to_owned())
    );
    assert_eq!(
        lane_lag_label(MIN_LIVE_LANE_WINDOW_MS, Some(TapeAge::NothingYet(90_000))),
        Some("no print for 1 min 30 s".to_owned()),
        "an empty tape is worth saying at any zoom"
    );

    // A degenerate window must not divide the label by zero or claim a
    // current tape is late.
    assert_eq!(lane_lag_label(0, None), None);
    assert_eq!(
        lane_lag_label(0, behind(5_000)),
        Some("no print for 5 s".to_owned())
    );
}

/// A menu that offers "auto" against "30 s" is asking the trader to
/// compare durations, so the automatic entry has to state the one it
/// currently amounts to.
#[test]
fn the_automatic_entry_states_the_duration_it_currently_works_out_to() {
    let following = LaneWindow::default();
    assert_eq!(lane_window_label(following, Some(8_000)), "auto (≈ 8 s)");
    assert_eq!(
        lane_window_label(following, Some(90_000)),
        "auto (≈ 1 min 30 s)"
    );
    // With no bars to measure, it names the policy rather than inventing
    // a number.
    assert_eq!(lane_window_label(following, None), "auto");
    // A zoomed automatic window reports what it shows, not the reference.
    let zoomed = LaneWindow::Auto { zoom: 4.0 };
    assert_eq!(lane_window_label(zoomed, Some(8_000)), "auto (≈ 2 s)");

    for (ms, expected) in [
        (250, "250 ms"),
        (15_000, "15 s"),
        (60_000, "1 min"),
        (120_000, "2 min"),
        (300_000, "5 min"),
    ] {
        assert_eq!(
            lane_window_label(LaneWindow::Fixed { ms }, Some(8_000)),
            expected
        );
    }
    // Every preset the menu offers reads as the round number it was
    // chosen as.
    for ms in LANE_WINDOW_PRESETS_MS {
        let label = lane_window_label(LaneWindow::Fixed { ms }, Some(8_000));
        assert!(!label.contains("ms"), "{label} is not how a trader says it");
    }

    // Selecting the automatic entry while already following the bars must
    // not reset a zoom the trader set; a preset only matches its own
    // duration.
    assert!(same_lane_window(zoomed, LaneWindow::default()));
    assert!(same_lane_window(
        LaneWindow::Fixed { ms: 60_000 },
        LaneWindow::Fixed { ms: 60_000 }
    ));
    assert!(!same_lane_window(
        LaneWindow::Fixed { ms: 60_000 },
        LaneWindow::Fixed { ms: 30_000 }
    ));
    assert!(!same_lane_window(zoomed, LaneWindow::Fixed { ms: 60_000 }));
}

/// `auto` while following the bars and filed so keeps its zoom; a fixed window
/// in force is still filed, and a different window is always asked for.
#[test]
fn only_auto_while_following_the_bars_picks_nothing() {
    let (auto, zoomed) = (LaneWindow::default(), LaneWindow::Auto { zoom: 4.0 });
    let minute = LaneWindow::Fixed { ms: 60_000 };
    assert_eq!(lane_window_pick(zoomed, auto, auto), None);
    assert_eq!(lane_window_pick(zoomed, zoomed, auto), None);
    assert_eq!(lane_window_pick(minute, minute, minute), Some(minute));
    assert_eq!(lane_window_pick(zoomed, auto, minute), Some(minute));
    assert_eq!(lane_window_pick(minute, minute, auto), Some(auto));
}

/// The setting decides, not the view: a tape the wheel or a call navigated to
/// `auto` over a filed fixed window files `auto` when it is picked, and a
/// navigated fixed window over a filed `auto` moves back to following the bars.
#[test]
fn picking_auto_files_it_over_a_filed_fixed_window() {
    let (auto, zoomed) = (LaneWindow::default(), LaneWindow::Auto { zoom: 2.0 });
    let minute = LaneWindow::Fixed { ms: 60_000 };
    assert_eq!(lane_window_pick(zoomed, minute, auto), Some(auto));
    assert_eq!(lane_window_pick(auto, minute, auto), Some(auto));
    assert_eq!(lane_window_pick(minute, auto, auto), Some(auto));
}

/// The tape's own clock labels: round instants inside the window, on the
/// finest step that fits the room, newest last.
#[test]
fn tape_time_ticks_fall_on_round_instants_inside_the_window() {
    // 15 s ending at 100.5 s, room for four labels: every 5 s.
    assert_eq!(
        lane_time_ticks(100_500, 15_000, 4),
        vec![90_000, 95_000, 100_000]
    );
    // More room, a finer step.
    assert_eq!(
        lane_time_ticks(100_500, 15_000, 8),
        vec![
            86_000, 88_000, 90_000, 92_000, 94_000, 96_000, 98_000, 100_000
        ]
    );
    // A window edge on a round instant is labelled, and counts.
    assert_eq!(lane_time_ticks(60_000, 60_000, 2), vec![0, 60_000]);
    // Nothing to label.
    assert!(lane_time_ticks(100_000, 0, 4).is_empty());
    assert!(lane_time_ticks(100_000, 15_000, 0).is_empty());
}
