use super::*;
use crate::config::DEFAULT_BUBBLE_CLUSTER_MS;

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

/// Volume dots on the candles stay small, so the candle is what reads
/// there: the largest radius is a share of the style's, never under the
/// smallest. The tape keeps the full range.
#[test]
fn candle_dots_are_small_and_tape_dots_are_not() {
    use crate::config::CANDLE_DOT_RADIUS_SHARE;
    assert_eq!(CANDLE_DOT_RADIUS_SHARE, 0.4);
    let lane = LiveLaneStyle::default();
    let bubbles = BubbleStyle {
        min_radius: 2.0,
        max_radius: 15.0,
        ..BubbleStyle::default()
    };
    assert_eq!(lane.pane_radii(&bubbles, false, true), (2.0, 6.0));
    assert_eq!(lane.pane_radii(&bubbles, true, true), (2.0, 15.0));
    assert_eq!(lane.pane_radii(&bubbles, false, false), (2.0, 15.0));
    let fat_min = BubbleStyle {
        min_radius: 9.0,
        ..bubbles
    };
    assert_eq!(lane.pane_radii(&fat_min, false, true), (9.0, 9.0));
}

/// The lane is a pane of the chart, so its width is a share of the chart
/// and nothing else — the candle zoom has no say in it at all.
#[test]
fn the_lane_takes_a_share_of_the_chart_and_never_more_than_the_ceiling() {
    let lane = LiveLaneStyle::default();
    assert!((lane.resolved_width_px(1_000.0) - 350.0).abs() < 0.01);
    assert!((lane.resolved_width_px(600.0) - 210.0).abs() < 0.01);

    // A wider share takes more of the same chart, up to the ceiling.
    let wide = LiveLaneStyle {
        width_share: 0.99,
        ..LiveLaneStyle::default()
    };
    let mut capped = wide.clone();
    capped.sanitize();
    assert_eq!(capped.width_share, MAX_LIVE_LANE_SHARE);
    let ceiling = 1_000.0 * MAX_LIVE_LANE_SHARE;
    assert!((capped.resolved_width_px(1_000.0) - ceiling).abs() < 0.01);
    // Even unsanitized input cannot reach past the ceiling.
    assert!(wide.resolved_width_px(1_000.0) <= ceiling + 0.01);

    // Degenerate charts get no lane rather than a width the layout would
    // have to invent a meaning for.
    assert_eq!(lane.resolved_width_px(f32::NAN), 0.0);
    assert_eq!(lane.resolved_width_px(0.0), 0.0);
    // A tiny share stays a band rather than a hairline...
    let sliver = LiveLaneStyle {
        width_share: MIN_LIVE_LANE_SHARE,
        ..LiveLaneStyle::default()
    };
    assert!(sliver.resolved_width_px(200.0) >= MIN_LIVE_LANE_WIDTH_PX);
    // ...unless the chart itself is smaller than the floor, where the cap
    // wins and the tape still leaves history half the window.
    assert!((sliver.resolved_width_px(20.0) - 10.0).abs() < 0.01);
}

/// The lane's own zoom: same band, a different amount of market time in
/// it. Zooming out has to aggregate as well as compress, or the crowd it
/// creates is unreadable.
#[test]
fn the_lane_zoom_scales_the_window_and_the_clustering_with_it() {
    let reference = 8_000; // a typical bar of eight seconds
    let default = LiveLaneStyle {
        cluster_ms: Some(100),
        ..LiveLaneStyle::default()
    };
    assert_eq!(default.window_ms(reference), 8_000);
    assert_eq!(
        default.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        100
    );

    // Zoomed out: four times the market time in the same band, and a
    // cluster four times as long — so a cluster keeps its width on screen.
    let out = LiveLaneStyle {
        window: LaneWindow::Auto { zoom: 0.25 },
        ..default.clone()
    };
    assert_eq!(out.window_ms(reference), 32_000);
    assert_eq!(
        out.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        400
    );

    // Zoomed in: a quarter of the time, a quarter of the window.
    let into = LiveLaneStyle {
        window: LaneWindow::Auto { zoom: 4.0 },
        ..default.clone()
    };
    assert_eq!(into.window_ms(reference), 2_000);
    assert_eq!(
        into.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        25
    );

    // Raw is a choice, not a size: it survives every zoom.
    let raw = LiveLaneStyle {
        cluster_ms: Some(0),
        window: LaneWindow::Auto {
            zoom: MIN_LIVE_LANE_ZOOM,
        },
        ..LiveLaneStyle::default()
    };
    assert_eq!(
        raw.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        0
    );

    // Bounds hold whatever the bars did: a session-long reference cannot
    // turn the tape into a second chart, and a burst cannot make it an
    // instant wide.
    let out = LiveLaneStyle {
        window: LaneWindow::Auto {
            zoom: MIN_LIVE_LANE_ZOOM,
        },
        ..LiveLaneStyle::default()
    };
    assert_eq!(out.window_ms(i64::MAX), MAX_LIVE_LANE_WINDOW_MS);
    let into = LiveLaneStyle {
        window: LaneWindow::Auto {
            zoom: MAX_LIVE_LANE_ZOOM,
        },
        ..LiveLaneStyle::default()
    };
    assert_eq!(into.window_ms(1), MIN_LIVE_LANE_WINDOW_MS);
    assert_eq!(into.effective_cluster_ms(1, 8_000), 1);
}

/// A pinned window is a window like any other: it resolves whatever the
/// bars do, and the clustering scales with it exactly as the zoom's does.
/// Without that second half a two-minute tape draws two minutes of prints
/// at a tape's density, which is a smear.
#[test]
fn a_pinned_window_ignores_the_bars_and_clusters_like_the_width_it_is() {
    let reference = 8_000; // a typical bar of eight seconds
    let pinned = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: 120_000 },
        cluster_ms: Some(100),
        ..LiveLaneStyle::default()
    };
    // Two minutes is two minutes, whatever the bars are doing...
    assert_eq!(pinned.window_ms(reference), 120_000);
    assert_eq!(pinned.window_ms(1), 120_000);
    assert_eq!(pinned.window_ms(600_000), 120_000);
    // ...and fifteen times the automatic window gathers fifteen times the
    // market time into each mark.
    assert_eq!(
        pinned.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        1_500
    );
    // Past the clustering ceiling the scaling stops rather than running
    // away: a mark may gather a crowd, never a whole tape.
    let widest = LiveLaneStyle {
        window: LaneWindow::Fixed {
            ms: MAX_LIVE_LANE_WINDOW_MS,
        },
        ..pinned.clone()
    };
    assert_eq!(
        widest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        MAX_BUBBLE_CLUSTER_MS
    );
    let modest = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: 16_000 },
        ..pinned.clone()
    };
    assert_eq!(
        modest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        200,
        "twice the automatic window, twice the cluster"
    );
    // A narrower pinned window buys detail, the same way zooming in does.
    let narrow = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: 4_000 },
        ..pinned.clone()
    };
    assert_eq!(
        narrow.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        50
    );
    // A wider tape always gathers more than a narrower one — the property
    // the numbers above are examples of.
    assert!(
        modest.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference)
            > narrow.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference)
    );
    // Raw is a choice, not a size: it survives a pinned window too.
    let raw = LiveLaneStyle {
        cluster_ms: Some(0),
        ..pinned
    };
    assert_eq!(
        raw.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, reference),
        0
    );

    // Absurd durations are clamped to what the tape can draw, both ends.
    let mut wild = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: i64::MAX },
        ..LiveLaneStyle::default()
    };
    wild.sanitize();
    assert_eq!(
        wild.window,
        LaneWindow::Fixed {
            ms: MAX_LIVE_LANE_WINDOW_MS
        }
    );
    let mut tiny = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: 0 },
        ..LiveLaneStyle::default()
    };
    tiny.sanitize();
    assert_eq!(
        tiny.window,
        LaneWindow::Fixed {
            ms: MIN_LIVE_LANE_WINDOW_MS
        }
    );
}

/// The gesture over the tape edits whichever language the window is in,
/// and never swaps the language underneath the trader.
#[test]
fn a_zoom_gesture_never_changes_which_mode_the_tape_is_in() {
    let mut following = LaneWindow::default();
    following.zoom_by(2.0);
    assert_eq!(following, LaneWindow::Auto { zoom: 2.0 });

    let mut pinned = LaneWindow::Fixed { ms: 60_000 };
    pinned.zoom_by(2.0);
    assert_eq!(
        pinned,
        LaneWindow::Fixed { ms: 30_000 },
        "zooming in halves the pinned window; it does not return to automatic"
    );
    pinned.zoom_by(0.5);
    assert_eq!(pinned, LaneWindow::Fixed { ms: 60_000 });

    // A pinned window cannot be dragged out of the drawable range.
    let mut floor = LaneWindow::Fixed {
        ms: MIN_LIVE_LANE_WINDOW_MS,
    };
    floor.zoom_by(1_000.0);
    assert_eq!(
        floor,
        LaneWindow::Fixed {
            ms: MIN_LIVE_LANE_WINDOW_MS
        }
    );

    // A meaningless gesture is refused rather than applied as garbage.
    let mut untouched = LaneWindow::Fixed { ms: 60_000 };
    untouched.zoom_by(f32::NAN);
    untouched.zoom_by(0.0);
    untouched.zoom_by(-1.0);
    assert_eq!(untouched, LaneWindow::Fixed { ms: 60_000 });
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

/// Every preset written before the tape had a window mode says "follow the
/// bars" by saying nothing, and has to keep drawing what it drew.
#[test]
fn a_file_from_before_the_mode_existed_opens_exactly_as_it_did() {
    let old: LiveLaneStyle = toml::from_str(
        "width_share = 0.4\ntime_zoom = 2.0\nradius_scale = 1.5\nshow_marks = false\n",
    )
    .unwrap();
    assert_eq!(old.window, LaneWindow::Auto { zoom: 2.0 });
    assert_eq!(
        old.window_ms(8_000),
        4_000,
        "the same window it always drew"
    );
    assert!((old.width_share - 0.4).abs() < 1e-6);
    assert!(!old.show_marks);
    // A file that never named the tape's layers gets the tape's defaults —
    // there is nothing to inherit from any more.
    assert!(
        old.enabled,
        "a file from before the switch opens with a tape"
    );
    assert!(old.show_depth && old.show_aggressions);

    // A file that said `false` said it on purpose, and is still obeyed —
    // the one thing the switch to a plain `bool` may not quietly discard.
    let chosen: LiveLaneStyle =
        toml::from_str("show_depth = false\nshow_aggressions = false\nenabled = false\n").unwrap();
    assert!(!chosen.show_depth, "an explicit no stays a no");
    assert!(!chosen.show_aggressions);
    assert!(!chosen.enabled, "and a tape put away stays away");

    // A file this build writes round-trips, in both languages.
    for window in [
        LaneWindow::default(),
        LaneWindow::Auto { zoom: 0.5 },
        LaneWindow::Fixed { ms: 120_000 },
    ] {
        let style = LiveLaneStyle {
            window,
            enabled: false,
            show_depth: false,
            show_aggressions: true,
            ..LiveLaneStyle::default()
        };
        let text = toml::to_string(&style).unwrap();
        assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), style);
    }

    // Pinning parks the zoom at its default rather than hoarding the last
    // one: "automatic" means the bars decide, not that a multiplier is
    // waiting to reappear.
    let pinned = LiveLaneStyle {
        window: LaneWindow::Fixed { ms: 60_000 },
        ..LiveLaneStyle::default()
    };
    let text = toml::to_string(&pinned).unwrap();
    assert!(text.contains("window_ms = 60000"), "{text}");
    assert!(text.contains("time_zoom = 1.0"), "{text}");
}

#[test]
fn the_lane_overrides_only_what_it_was_given() {
    let bubbles = BubbleStyle::default();
    let tuned = LiveLaneStyle {
        cluster_ms: Some(50),
        radius_scale: 2.0,
        ..LiveLaneStyle::default()
    };
    assert_eq!(
        tuned.effective_cluster_ms(DEFAULT_BUBBLE_CLUSTER_MS, 8_000),
        50
    );
    let (min, max) = tuned.scaled_radii(&bubbles);
    assert!((min - bubbles.min_radius * 2.0).abs() < 1e-4);
    assert!((max - bubbles.max_radius * 2.0).abs() < 1e-4);
    // Even an absurd scale stays inside the radius bounds the renderer
    // was built for, and never inverts the range.
    let huge = LiveLaneStyle {
        radius_scale: MAX_LIVE_LANE_RADIUS_SCALE,
        ..LiveLaneStyle::default()
    };
    let (min, max) = huge.scaled_radii(&BubbleStyle {
        min_radius: MAX_BUBBLE_MIN_RADIUS,
        max_radius: MAX_BUBBLE_MAX_RADIUS,
        ..BubbleStyle::default()
    });
    assert!(min <= max);
    assert!(max <= MAX_BUBBLE_MAX_RADIUS);
    assert!(min <= MAX_BUBBLE_MIN_RADIUS);
}

/// Tape only: the tape is the whole pane, whatever share was asked for,
/// and a tape that is switched off still reserves nothing.
#[test]
fn a_tape_only_lane_takes_the_whole_chart() {
    let tape_only = LiveLaneStyle {
        tape_only: true,
        width_share: MIN_LIVE_LANE_SHARE,
        ..LiveLaneStyle::default()
    };
    assert_eq!(tape_only.resolved_width_px(1_000.0), 1_000.0);
    assert_eq!(tape_only.resolved_width_px(0.0), 0.0);
    assert_eq!(tape_only.resolved_width_px(f32::NAN), 0.0);
    let off = LiveLaneStyle {
        enabled: false,
        ..tape_only
    };
    assert_eq!(off.resolved_width_px(1_000.0), 0.0);
    // Off, the lane keeps its share.
    let normal = LiveLaneStyle::default();
    assert!(!normal.tape_only, "off until someone asks");
    assert!((normal.resolved_width_px(1_000.0) - 350.0).abs() < 0.01);
}

/// A pane that never asked for tape only writes the file it always
/// wrote; one that did reads it back.
#[test]
fn tape_only_is_saved_only_when_on() {
    let text = toml::to_string(&LiveLaneStyle::default()).unwrap();
    assert!(!text.contains("tape_only"), "{text}");
    let old: LiveLaneStyle = toml::from_str(
        "width_share = 0.35
",
    )
    .unwrap();
    assert!(!old.tape_only);
    let on = LiveLaneStyle {
        tape_only: true,
        ..LiveLaneStyle::default()
    };
    let text = toml::to_string(&on).unwrap();
    assert!(text.contains("tape_only = true"), "{text}");
    assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), on);
}

/// The native tape is how the tape is processed, not how much of the pane
/// it takes: beside the candles it keeps its share of the chart, and only
/// tape only claims the whole canvas. Tape only implies the native tape,
/// so the full-width pane keeps drawing exactly what it drew.
#[test]
fn a_native_tape_beside_the_candles_keeps_its_share_of_the_chart() {
    let ordinary = LiveLaneStyle::default();
    assert!(!ordinary.native_tape, "off until someone asks");
    assert!(!ordinary.native());
    let beside = LiveLaneStyle {
        native_tape: true,
        ..LiveLaneStyle::default()
    };
    assert!(beside.native());
    assert!(!beside.tape_only);
    assert!(
        (beside.resolved_width_px(1_000.0) - 350.0).abs() < 0.01,
        "the candles keep the rest of the chart"
    );
    let full = LiveLaneStyle {
        tape_only: true,
        ..LiveLaneStyle::default()
    };
    assert!(full.native(), "tape only is always the native tape");
    assert_eq!(full.resolved_width_px(1_000.0), 1_000.0);
    let off = LiveLaneStyle {
        enabled: false,
        ..beside
    };
    assert_eq!(off.resolved_width_px(1_000.0), 0.0);
}

/// A pane that never asked for the native tape writes the file it always
/// wrote; one that did reads it back, and a file from before the switch
/// opens without it.
#[test]
fn native_tape_is_saved_only_when_on() {
    let text = toml::to_string(&LiveLaneStyle::default()).unwrap();
    assert!(!text.contains("native_tape"), "{text}");
    let old: LiveLaneStyle = toml::from_str("tape_only = true\n").unwrap();
    assert!(!old.native_tape, "tape only never writes the native switch");
    assert!(old.native(), "yet it still processes the tape natively");
    let on = LiveLaneStyle {
        native_tape: true,
        ..LiveLaneStyle::default()
    };
    let text = toml::to_string(&on).unwrap();
    assert!(text.contains("native_tape = true"), "{text}");
    assert!(!text.contains("tape_only"), "{text}");
    assert_eq!(toml::from_str::<LiveLaneStyle>(&text).unwrap(), on);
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

/// A look saved before the strip preview had its own switch: depth
/// averaging on meant the strip showed the current book, and it still
/// does. Averaging off and no switch keeps the strip empty (WIN), an
/// explicit switch wins either way, and an absent switch stays absent.
#[test]
fn an_absent_forward_preview_follows_depth_averaging() {
    let old: LiveLaneStyle = toml::from_str("depth_time_averaging = true\n").unwrap();
    assert!(old.forward_book_preview, "the trader's saved BTC look");
    let quiet: LiveLaneStyle = toml::from_str("native_tape = true\n").unwrap();
    assert!(
        !quiet.forward_book_preview,
        "a WIN look keeps the strip empty"
    );
    for averaging in [false, true] {
        for explicit in [false, true] {
            let text =
                format!("depth_time_averaging = {averaging}\nforward_book_preview = {explicit}\n");
            let style: LiveLaneStyle = toml::from_str(&text).unwrap();
            assert_eq!(style.forward_book_preview, explicit, "{text}");
            let again = toml::to_string(&style).unwrap();
            assert_eq!(toml::from_str::<LiveLaneStyle>(&again).unwrap(), style);
        }
    }
    let rewritten = toml::to_string(&old).unwrap();
    assert!(!rewritten.contains("forward_book_preview"), "{rewritten}");
    assert_eq!(toml::from_str::<LiveLaneStyle>(&rewritten).unwrap(), old);
}
