//! The order-flow controller's tests: tape and lane switches, the lane
//! divider, capture and grouping, scripted starvation and the pipeline's
//! projection, on the test host's threads.
use super::super::*;
use super::{pane_on, print_pane_on};
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_chart::live_strip;
use quantick_layers::OrderflowSwitch;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use quantick_orderflow::engine::CaptureStatus;
use quantick_orderflow::{
    BubbleStyle, LaneView, MAX_LIVE_LANE_WINDOW_MS, MAX_LIVE_LANE_ZOOM, MIN_LIVE_LANE_ZOOM,
};
use quantick_stores::bubble_presets::{BubblePreset, PresetSource, embedded};
use rust_decimal::prelude::ToPrimitive as _;

#[test]
fn a_direct_read_of_the_capture_bucket_leaves_the_mirror_agreeing() {
    // The worker is flushed but the view is deliberately NOT synced: a sync
    // would write the mirror by itself and the test would pass either way.
    let mut view = pane_on("WINV26");
    let before = view.published().base_price_grouping;
    view.observe_tape_price_grid(Decimal::from(5), Some(Decimal::from(140_000)));
    view.worker.flush();

    let direct = view.capture_grouping_now();
    assert_ne!(direct, before, "the engine never took the tape's grid");
    assert_eq!(direct, Decimal::from(5));
    assert_eq!(
        view.published().base_price_grouping,
        direct,
        "the mirror the other pane reads disagrees with the mailbox this one read",
    );
}
#[test]
fn the_toolbar_switches_move_the_candles_and_never_the_tape() {
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.config.show_depth = true;
    view.config.show_aggressions = true;
    // The tape opens with both layers, whatever the candles are doing.
    assert!(
        view.cached_config().lane_enabled(),
        "and with a band to draw them on"
    );
    assert!(view.config.lane_depth_visible() && view.cached_config().lane_aggressions_visible());

    // Movement 1 and 2: both layers off on the candles.
    view.switch_layer(OrderflowSwitch::Depth, false);
    view.switch_layer(OrderflowSwitch::Bubbles, false);
    assert!(!view.depth_visible() && !view.cached_config().show_aggressions);
    assert!(view.enabled(), "hiding the book never stops its recorder");
    assert!(
        view.config.lane_depth_visible(),
        "the tape still has the book — the whole point"
    );
    assert!(
        view.cached_config().lane_aggressions_visible(),
        "and the prints"
    );
    assert!(
        view.config.depth_visible_anywhere(),
        "a frame the tape is still reading may not be dropped under it"
    );

    // Movements 3 and 4: both back on. This is the direction that used to
    // drag the tape along, because an inheriting lane had no answer of its
    // own to keep.
    view.switch_layer(OrderflowSwitch::TapeDepth, false);
    view.switch_layer(OrderflowSwitch::TapeBubbles, false);
    view.switch_layer(OrderflowSwitch::Depth, true);
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    assert!(view.depth_visible() && view.cached_config().show_aggressions);
    assert!(
        !view.config.lane_depth_visible() && !view.cached_config().lane_aggressions_visible(),
        "the candles come back alone: the toolbar is not the tape's switch"
    );

    // And a tape whose layers were never touched is still not the
    // toolbar's to move — the case a fresh launch is in.
    let mut fresh = pane_on("BTCUSDT");
    fresh.config.enabled = true;
    assert!(
        !fresh.cached_config().show_aggressions,
        "the candles open without them"
    );
    assert!(
        fresh.cached_config().lane_aggressions_visible(),
        "the tape opens with them"
    );
    fresh.switch_layer(OrderflowSwitch::Bubbles, true);
    fresh.switch_layer(OrderflowSwitch::Bubbles, false);
    assert!(
        fresh.cached_config().lane_aggressions_visible(),
        "there and back again, and the tape never moved"
    );
}

/// The tape's own switch: one click takes the band off the canvas, another
/// puts back the tape that was taken away.
#[test]
fn the_tape_switch_takes_the_band_away_and_gives_it_back_unchanged() {
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.switch_layer(OrderflowSwitch::TapeDepth, false);
    assert!(view.cached_config().lane_enabled() && view.cached_config().lane_aggressions_visible());

    view.switch_layer(OrderflowSwitch::Tape, false);
    assert!(!view.cached_config().lane_enabled());
    assert_eq!(
        view.config.live_lane.resolved_width_px(1_000.0),
        0.0,
        "no band is reserved, so the candles take the whole canvas"
    );
    assert!(
        !view.config.aggressions_visible_anywhere(),
        "and nothing is projected for a tape that is not there"
    );
    assert!(
        view.cached_config().lane_aggressions_visible() && !view.config.lane_depth_visible(),
        "the tape's own layer switches are not touched"
    );

    view.switch_layer(OrderflowSwitch::Tape, true);
    assert!(view.cached_config().lane_enabled());
    assert!(
        view.cached_config().lane_aggressions_visible() && !view.config.lane_depth_visible(),
        "the tape that comes back is the tape that went away"
    );
}

/// A preset can save a tape-only mode with the tape off. Asking for the
/// view it already shows commits nothing, so the preset stays unedited, and
/// the tape's switch lands on the mode it saved.
#[test]
fn a_saved_tape_only_is_kept_by_a_no_op_view_and_returned_by_the_switch() {
    use quantick_orderflow::LaneView;
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.config.live_lane.enabled = false;
    view.config.live_lane.tape_only = true;
    let saved = view.config.clone();

    assert!(!view.set_lane_view(LaneView::CandlesOnly));
    assert_eq!(view.config, saved, "nothing to mark edited");

    view.switch_layer(OrderflowSwitch::Tape, true);
    assert_eq!(view.config.live_lane.view(), LaneView::TapeOnly);
}

/// Hiding the map over the candles must not delete the tape. The lane is
/// anchored on the live instant, and that instant used to be answered from
/// the candles' switch alone — so clearing them took the band, its bubbles
/// and its strip with it, which is the whole defect this split exists to
/// remove.
#[test]
fn clearing_the_candles_does_not_delete_the_tape_itself() {
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.config.show_depth = true;
    assert!(view.config.depth_visible_anywhere());

    // Candles clear, tape keeps the map: the anchor survives, so there is
    // still a lane to draw on.
    view.switch_layer(OrderflowSwitch::Depth, false);
    assert!(!view.config.depth_visible());
    assert!(
        view.config.depth_visible_anywhere(),
        "the tape still draws the map, so the lane still has an anchor"
    );

    // Both maps clear, and the tape is still a tape. This is the line the
    // old assertion had backwards: it demanded `None` here, which is a
    // trader switching two map layers off and watching the whole band —
    // bubbles, time axis and the menu that configures it — disappear.
    view.switch_layer(OrderflowSwitch::TapeDepth, false);
    assert!(!view.config.depth_visible_anywhere());
    view.config.live_lane.show_aggressions = true;
    assert!(
        view.config.lane_aggressions_drawn(),
        "the tape draws its bubbles off the trade stream, map or no map"
    );
    assert!(
        view.config.any_layer_enabled(),
        "the tape is still reading, so the live edge may not be gated shut              (that the edge itself comes from prints is proven in `history` and              `orderflow_engine`)"
    );

    // Only when nothing at all is on does the lane stand down. The best
    // bid/ask lines are a tape layer too: on, they keep it reading.
    view.config.live_lane.show_aggressions = false;
    view.config.show_aggressions = false;
    view.config.projection_demand = false;
    assert!(
        view.config.any_layer_enabled(),
        "the tape's lines still draw"
    );
    view.config.live_lane.bbo_lines = false;
    assert!(!view.config.any_layer_enabled());
    assert_eq!(view.live_end_ms(), None);
}

/// The tape's window is one field, reachable from the menu and the dock,
/// and a gesture edits whichever language it is in.
#[test]
fn the_tape_window_is_one_field_whichever_door_it_is_set_from() {
    let mut view = pane_on("BTCUSDT");
    assert_eq!(view.live_lane_window(), LaneWindow::default());

    view.set_live_lane_window(LaneWindow::Fixed { ms: 120_000 });
    assert_eq!(view.live_lane_window(), LaneWindow::Fixed { ms: 120_000 });
    assert_eq!(
        view.config.live_lane.window,
        LaneWindow::Fixed { ms: 120_000 },
        "the menu and the dock read the same field"
    );
    // A pinned tape shows that much market time whatever the bars did.
    assert_eq!(view.live_lane_window_ms(&[]), 120_000);

    // The gesture edits the pinned duration and does not fall back to
    // following the bars.
    view.zoom_live_lane(2.0);
    assert_eq!(view.live_lane_window(), LaneWindow::Fixed { ms: 60_000 });

    // An out-of-range choice is clamped rather than stored to be drawn.
    view.set_live_lane_window(LaneWindow::Fixed { ms: i64::MAX });
    assert_eq!(
        view.live_lane_window(),
        LaneWindow::Fixed {
            ms: MAX_LIVE_LANE_WINDOW_MS
        }
    );

    view.set_live_lane_window(LaneWindow::default());
    assert_eq!(view.live_lane_window(), LaneWindow::default());
}

#[test]
fn presets_apply_only_the_bubble_section() {
    use quantick_orderflow::LiveLaneStyle;
    let mut view = pane_on("BTCUSDT");
    let before = view.config.clone();
    let mut presets = embedded();
    presets.upsert(BubblePreset {
        palette: quantick_orderflow::config::theme::PaletteChoice::Inherited,
        name: "wide".to_owned(),
        tick_bubbles: None,
        cluster_ms: 100,
        dust_merge_ms: 3_000,
        candle_summary: true,
        overlap_merge: false,
        volume_dot_full_quantity: 1_000.0,
        volume_dot_auto_full: false,
        volume_dot_ignore_opening_burst_in_scale: false,
        region_rows: 3,
        region_ms: 2_000,
        bubbles: BubbleStyle {
            max_radius: 42.0,
            side_offset: 8.0,
            ..BubbleStyle::default()
        },
        live_lane: LiveLaneStyle {
            width_share: 0.5,
            window: LaneWindow::Auto { zoom: 2.0 },
            cluster_ms: Some(50),
            radius_scale: 1.6,
            show_marks: true,
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: false,
            depth_time_averaging: false,
            forward_book_preview: false,
            bbo_lines: true,
            stable_size: false,
            tape_only: false,
            fold_market_closed: true,
            market_hold: Default::default(),
            old_tape_fold: Default::default(),
            drag_close: None,
            shut_by_drag: false,
            pane_set: false,
        },
    });
    view.look = BubbleLook::open(
        (presets, PresetSource::Embedded, None),
        &mut HeatmapConfig::default(),
    );
    assert!(view.apply_preset("wide"), "a stored name applies");
    assert_eq!(view.config.bubbles.max_radius, 42.0);
    assert_eq!(view.config.bubble_cluster_ms, 100);
    assert_eq!(view.config.bubble_dust_merge_ms, 3_000);
    assert!(view.config.bubble_candle_summary);
    assert_eq!(view.config.live_lane.cluster_ms, Some(50));
    // The Tape's width and window are the trader's, never a look's.
    let (kept, lane) = (&before.live_lane, &view.config.live_lane);
    assert_eq!(
        (lane.width_share, &lane.window),
        (kept.width_share, &kept.window)
    );
    assert_eq!(view.look.look_name(), "wide");
    assert_eq!(view.look.name_draft(), "wide");
    // Untouched: the layer switch, retention, grouping, gamma, capture bucket.
    assert_eq!(view.config.show_aggressions, before.show_aggressions);
    assert_eq!(view.config.retention_ms, before.retention_ms);
    assert_eq!(view.config.display_grouping, before.display_grouping);
    assert_eq!(view.config.gamma, before.gamma);
    assert_eq!(view.config.price_grouping, before.price_grouping);

    // An unknown name changes nothing at all, and says so.
    let after = view.config.clone();
    assert!(!view.apply_preset("nope"));
    assert_eq!(view.config, after);
    assert_eq!(view.look.look_name(), "wide");
}

fn snapshot_event(generation: u64) -> DepthEvent {
    DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation,
        observed_at_ms: 1_100,
        effective_at_ms: 999,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(5)).unwrap()],
            vec![BookLevel::new(Decimal::from(101), Decimal::from(6)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1000,
            },
        ),
    }
}

fn bar(open_time: i64, close_time: i64) -> Bar {
    Bar {
        open_time,
        close_time,
        open: Decimal::from(100),
        high: Decimal::from(102),
        low: Decimal::from(98),
        close: Decimal::from(101),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn visible_timeline(bars: &[Bar]) -> VisibleBarTimeline<'_> {
    VisibleBarTimeline::new(0, 0, bars, None)
}

/// The last bar of a view panned back ends where the next one opens, as it
/// does inside a view; the newest closed bar at the forming one's open.
#[test]
fn a_view_panned_back_ends_where_its_next_bar_opens() {
    use quantick_chart::flow_geometry::{FlowRect, FlowWindowInputs};
    let closed: Vec<Bar> = (0..300)
        .map(|at| bar(at * 1_000, at * 1_000 + 700))
        .collect();
    let forming = bar(300_000, 300_100);
    let canvas = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 100.0,
        bottom: 100.0,
    };
    let viewport = quantick_chart::viewport::Viewport::new();
    for prefix_len in [0, 20] {
        let window = FlowWindow::new(FlowWindowInputs {
            viewport: &viewport,
            total: 301,
            prefix_len,
            start: 100,
            end: 110,
            closed_total: 300,
            chart: canvas,
            history: canvas,
            lane_width_px: 0.0,
        });
        let (prefix, own) = closed.split_at(prefix_len);
        for end in [window.projected.1, 300, 301] {
            let mut window = window.clone();
            window.projected.1 = end;
            let series = (prefix, own, Some(&forming));
            let view = VisibleBarTimeline::of_window(1, &window, series);
            let last = view.closed_bars().pop().expect("a bar");
            let ends = if end > 300 {
                299_700
            } else {
                end as i64 * 1_000
            };
            assert_eq!(last.close_time, ends, "prefix {prefix_len}, to {end}");
        }
    }
    let late = bar(299_000, 300_100);
    let mut window = FlowWindow::new(FlowWindowInputs {
        viewport: &viewport,
        total: 301,
        prefix_len: 0,
        start: 290,
        end: 300,
        closed_total: 300,
        chart: canvas,
        history: canvas,
        lane_width_px: 0.0,
    });
    window.projected.1 = 300;
    let view = VisibleBarTimeline::of_window(1, &window, (&[], &closed, Some(&late)));
    let last = view.closed_bars().pop().expect("a bar");
    assert_eq!(last.close_time, 299_700, "the next bar opens no later");
}

#[test]
fn capture_reads_as_syncing_only_while_enabled_and_settling() {
    let mut view = pane_on("BTCUSDT");
    assert!(!view.is_syncing(), "disabled capture is not a wait");

    view.set_enabled(true, 10);
    view.flush_for_test();
    assert!(view.is_syncing(), "connecting reads as a wait");

    view.set_enabled(false, 20);
    view.flush_for_test();
    assert!(!view.is_syncing(), "turning capture off ends the wait");
}

#[test]
fn worker_round_trip_publishes_book_state_and_frame() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    // Advance book time so the open runs have visible width.
    view.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_050,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    view.flush_for_test();
    assert_eq!(view.health().status, "connecting");
    assert_eq!(view.health().active_levels, 2);

    let bars = [bar(900, 1_100)];
    // First call queues the projection; the frame appears after a flush.
    let first = view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
        &mut (),
    );
    assert!(first.is_none());
    view.flush_for_test();
    let frame = view
        .project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut (),
        )
        .expect("published frame");
    assert!(frame.projection.enabled);
    assert!(!frame.projection.cells.is_empty());
}

/// Crossing a close threshold mid-drag tears nothing down, and asks nothing of
/// the asset; the release writes the view once. Beside on a held pane releases
/// it, the call `orderflow.tape.fold.set` open makes.
#[test]
fn a_drag_past_the_threshold_commits_only_at_the_release() {
    let mut view = pane_on("BTCUSDT");
    view.config.live_lane.width_share = 0.42;
    let before = view.config.clone();
    for delta in [10_000.0, -10_000.0, 10_000.0] {
        view.resize_live_lane(delta, 1_000.0);
        assert!(view.config.same_tape_grouping(&before), "{delta}");
        assert!(view.config.live_lane.enabled && !view.config.live_lane.tape_only);
    }
    view.release_lane_drag();
    assert_eq!(view.config.live_lane.view(), LaneView::CandlesOnly);
    assert_eq!(view.config.live_lane.drag_close, None);

    let mut held = pane_on("BTCUSDT");
    held.config.live_lane.width_share = 0.42;
    held.config.live_lane.market_hold.held = true;
    assert!(held.set_lane_view(LaneView::Beside), "changed");
    assert!(!held.config.live_lane.market_held());
    assert_eq!(
        held.config.live_lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// Dragging the divider is the width slider by another route, and past
/// either edge's threshold it closes that side instead of squeezing it.
#[test]
fn dragging_the_divider_resizes_the_lane_and_closes_at_the_edges() {
    let mut view = pane_on("BTCUSDT");
    let chart = 1_000.0;
    let before = view.config.live_lane.resolved_width_px(chart);

    // Drag left → a wider tape, pixel for pixel.
    view.resize_live_lane(-60.0, chart);
    assert!((view.config.live_lane.resolved_width_px(chart) - (before + 60.0)).abs() < 0.01);
    // Drag right → a narrower one.
    view.resize_live_lane(60.0, chart);
    assert!((view.config.live_lane.resolved_width_px(chart) - before).abs() < 0.01);

    // Past either edge a side closes, and the share it started from is kept.
    let share = view.config.live_lane.width_share;
    view.resize_live_lane(-10_000.0, chart);
    assert_eq!(view.config.live_lane.shown_view(), LaneView::TapeOnly);
    assert_eq!(view.config.live_lane.view(), LaneView::Beside, "only shown");
    view.resize_live_lane(10_000.0, chart);
    assert_eq!(
        view.config.live_lane.view(),
        LaneView::Beside,
        "back under the hand"
    );
    view.resize_live_lane(10_000.0, chart);
    assert_eq!(view.config.live_lane.shown_view(), LaneView::CandlesOnly);
    assert_eq!(view.config.live_lane.width_share, share);
    view.release_lane_drag();
    assert_eq!(
        view.config.live_lane.view(),
        LaneView::CandlesOnly,
        "written"
    );

    // A degenerate chart or a lost pointer changes nothing at all.
    let steady = view.config.live_lane.clone();
    view.resize_live_lane(f32::NAN, chart);
    view.resize_live_lane(-20.0, 0.0);
    assert_eq!(view.config.live_lane, steady);
}

/// The tape's own zoom, and the bounds that keep it a tape.
#[test]
fn zooming_the_lane_scales_its_window_and_stops_at_the_bounds() {
    let mut view = print_pane_on("BTCUSDT");
    view.config.volume_dots.enabled = false;
    view.commit_config_changes(HeatmapConfig::default());
    let bars = [bar(0, 8_000), bar(8_000, 16_000)];
    let unzoomed = view.live_lane_window_ms(&bars);
    assert_eq!(unzoomed, 8_000, "one typical bar of market time");

    view.zoom_live_lane(2.0);
    assert_eq!(view.live_lane_window_ms(&bars), 4_000, "half the time");
    view.zoom_live_lane(0.5);
    assert_eq!(view.live_lane_window_ms(&bars), unzoomed);

    view.zoom_live_lane(1_000.0);
    assert_eq!(
        view.config.live_lane.window,
        LaneWindow::Auto {
            zoom: MAX_LIVE_LANE_ZOOM
        }
    );
    view.zoom_live_lane(1e-6);
    assert_eq!(
        view.config.live_lane.window,
        LaneWindow::Auto {
            zoom: MIN_LIVE_LANE_ZOOM
        }
    );

    let steady = view.config.live_lane.clone();
    view.zoom_live_lane(0.0);
    view.zoom_live_lane(f32::NAN);
    assert_eq!(view.config.live_lane, steady);
}

#[test]
fn the_projection_request_window_clips_the_published_ladder() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 10);
    // One 99 bid and one 101 ask (see `snapshot_event`).
    view.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (100.0, 102.0),
        None,
        &mut (),
    );
    view.flush_for_test();

    let ladder = view.published.ladder.as_ref().expect("published ladder");
    assert!(
        ladder.bids.is_empty(),
        "the 99 bid sits outside the 100-102 window"
    );
    assert_eq!(prices_of(&ladder.asks), vec![Decimal::from(101)]);
    // The raw touch survives the clip on both sides.
    assert_eq!(
        ladder.best_bid.expect("best bid").price(),
        Decimal::from(99)
    );
    assert_eq!(
        ladder.best_ask.expect("best ask").price(),
        Decimal::from(101)
    );
}

fn prices_of(levels: &[BookLevel]) -> Vec<Decimal> {
    levels.iter().map(|level| level.price()).collect()
}

/// The scripted starved tape produces the real thing, not a caption.
///
/// The state this hook exists for — bubbles trailing the lane's right edge
/// and, past its window, gone from it — is a market condition: a book that
/// keeps changing while nothing prints. A capture cannot wait for one, and
/// forging the number into the axis would photograph a claim rather than a
/// chart. So the hook withholds prints from the tape through the feed's
/// own call, and the age the chart reports is one it genuinely observed.
#[test]
fn the_scripted_starved_tape_ages_for_real() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 10);
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    view.handle_depth_event(snapshot_event(10));
    // Prints stop reaching the tape two seconds after the first one.
    view.set_starve_tape_after_ms(2_000);

    let print_at = |view: &mut OrderflowPane<TestThreads>, agg_id: u64, timestamp_ms: i64| {
        view.record_trade(&Trade {
            agg_id,
            timestamp_ms,
            price: Decimal::from(100),
            quantity: Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
    };
    print_at(&mut view, 1, 10_000);
    print_at(&mut view, 2, 12_000);
    // Past the window: withheld, exactly as a market that stopped printing
    // would have withheld it.
    print_at(&mut view, 3, 14_000);
    print_at(&mut view, 4, 20_000);
    view.flush_for_test();
    assert_eq!(
        view.health().aggression_count,
        2,
        "the tape keeps what arrived before the hook's cutoff"
    );

    // The book carries on, which is the half that makes the gap visible.
    view.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 26_000,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    view.flush_for_test();
    assert_eq!(
        view.tape_age(),
        Some(quantick_orderflow::TapeAge::Behind(14_000)),
        "the chart reports the age it observed: 26 s of book, 12 s of tape"
    );

    // And with the hook unset the same view feeds every print, so nothing
    // a capture run does can leak into an ordinary session.
    let mut ordinary = pane_on("BTCUSDT");
    ordinary.set_enabled(true, 10);
    ordinary.switch_layer(OrderflowSwitch::Bubbles, true);
    ordinary.handle_depth_event(snapshot_event(10));
    for (agg_id, timestamp_ms) in [(1, 10_000), (2, 12_000), (3, 14_000), (4, 20_000)] {
        print_at(&mut ordinary, agg_id, timestamp_ms);
    }
    ordinary.flush_for_test();
    assert_eq!(ordinary.health().aggression_count, 4);
    assert_eq!(
        ordinary.tape_age(),
        None,
        "the tape is ahead of the book: nothing to declare"
    );

    // And with the bubbles switched off on every pane the question is not
    // asked at all: a tape the trader emptied has no missing marks to
    // explain, and a warn-coloured caption there invents a problem.
    let mut depth_only = pane_on("BTCUSDT");
    depth_only.set_enabled(true, 10);
    depth_only.switch_layer(OrderflowSwitch::Bubbles, true);
    depth_only.handle_depth_event(snapshot_event(10));
    print_at(&mut depth_only, 1, 6_000);
    depth_only.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 20_000,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    depth_only.flush_for_test();
    assert!(
        depth_only.tape_age().is_some(),
        "with the bubbles on the gap is worth declaring"
    );
    depth_only.switch_layer(OrderflowSwitch::Bubbles, false);
    depth_only.switch_layer(OrderflowSwitch::TapeBubbles, false);
    assert_eq!(
        depth_only.tape_age(),
        None,
        "no pane draws the bubbles, so nothing explains their absence"
    );
}

/// The starvation clock belongs to the market it is starving.
///
/// A capture run that switches symbol would otherwise open the new one on
/// a tape that is already dead — the hook photographing the leftovers of
/// the market before it rather than the state it was asked for.
#[test]
fn switching_symbol_restarts_the_scripted_starvation() {
    let mut view = pane_on("BTCUSDT");
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    view.set_starve_tape_after_ms(2_000);
    let print_at = |view: &mut OrderflowPane<TestThreads>, agg_id: u64, timestamp_ms: i64| {
        view.record_trade(&Trade {
            agg_id,
            timestamp_ms,
            price: Decimal::from(100),
            quantity: Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
    };
    print_at(&mut view, 1, 10_000);
    print_at(&mut view, 2, 20_000);
    view.flush_for_test();
    assert_eq!(view.health().aggression_count, 1, "the cutoff bit");

    view.reset_for_symbol("WINV26");
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    // The same instants that were past the old cutoff are the new tape's
    // first seconds, and they arrive.
    print_at(&mut view, 3, 20_000);
    print_at(&mut view, 4, 21_500);
    view.flush_for_test();
    assert_eq!(
        view.health().aggression_count,
        2,
        "the new market's tape opened starved"
    );
}

/// A hold short of a book that went on says so while that book is drawn and
/// synced, and the lane's edge reads the cap it really stops at.
#[test]
fn a_hold_short_of_a_book_that_went_on_is_said() {
    let mut view = pane_on("WINV26");
    let cap_ms = 10_000;
    view.config.enabled = true;
    view.config.show_depth = true;
    view.published.status = CaptureStatus::Live {
        generation: 1,
        last_update_id: 1,
    };
    view.published.live_end_ms = Some(cap_ms + 5_000);
    assert_eq!(view.book_held_at_ms(), None, "no hold");
    assert_eq!(view.cached_live_end_ms(), Some(cap_ms + 5_000));
    view.pane_tape
        .set_hold(Some(quantick_orderflow::tape_clock::TapeHold {
            last_print_ms: cap_ms,
            window_ms: 0,
        }));
    assert_eq!(view.book_held_at_ms(), Some(cap_ms));
    assert_eq!(
        view.cached_live_end_ms(),
        Some(cap_ms),
        "the edge stops there"
    );
    (view.config.show_depth, view.config.live_lane.show_depth) = (false, false);
    assert_eq!(view.book_held_at_ms(), None, "no heat, nothing held");
    view.config.show_depth = true;
    view.published.live_end_ms = Some(cap_ms);
    assert_eq!(view.book_held_at_ms(), None, "a book that stopped with it");
}

#[test]
fn bubbles_project_while_book_capture_stays_off() {
    let mut view = pane_on("BTCUSDT");
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    assert!(!view.enabled(), "the bubble layer must not start capture");

    view.record_trade(&Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::new(1_005, 1),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    view.flush_for_test();
    assert_eq!(view.health().aggression_count, 1);

    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
        &mut (),
    );
    view.flush_for_test();
    let frame = view
        .project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut (),
        )
        .expect("published frame");
    // One print, two marks, and both are meant: the tape draws it where it
    // landed, and the bar it belongs to counts it into the running summary
    // pie the active preset asks for. The tape exists here at all only
    // because the live edge now comes from prints — with capture off it
    // used to come from the book, so there was no tape and no mark on it.
    assert_eq!(
        frame
            .projection
            .aggressions
            .iter()
            .filter(|mark| mark.live)
            .count(),
        1,
        "the tape draws the print"
    );
    assert_eq!(
        frame
            .projection
            .aggressions
            .iter()
            .filter(|mark| !mark.live)
            .count(),
        1,
        "and its bar counts it into the summary"
    );
    assert_eq!(
        frame.projection.heat_cell_count(),
        0,
        "no map without capture"
    );

    // Turning the bubbles off over the candles does *not* close the
    // pipeline: the tape draws them too, and it was never asked to stop.
    // This is the split's whole point — the projection now answers to both
    // panes, so it stands down only when neither is reading it.
    view.switch_layer(OrderflowSwitch::Bubbles, false);
    assert!(
        view.cached_config().lane_aggressions_visible(),
        "the tape kept them"
    );
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_some(),
        "a tape nobody switched off may not lose the frame that feeds it"
    );

    // Switching the tape's own copy off too, and the tape's best bid/ask
    // lines (a layer of their own), leaves nobody reading, and the
    // pipeline closes exactly as it always did.
    view.switch_layer(OrderflowSwitch::TapeBubbles, false);
    view.edit_config(|config| config.live_lane.bbo_lines = false);
    view.flush_for_test();
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_none()
    );
}

/// The live strip is a consumer in its own right: it draws the forming
/// bar's clusters beside the price axis, from the same engine path the
/// bubbles use. Hiding the bubbles must not blank it — "essa parte deve
/// permanecer calculando … mesmo desabilitando a bolha".
#[test]
fn the_live_strip_alone_keeps_the_aggression_pipeline_running() {
    let mut view = pane_on("BTCUSDT");
    // No depth capture, no bubbles anywhere — the tape's included, so the
    // strip really is the only surface asking.
    view.switch_layer(OrderflowSwitch::Tape, false);
    view.set_projection_demand(true);
    assert!(!view.enabled(), "a strip must not start book capture");
    assert!(
        !view.cached_config().show_aggressions,
        "and it draws no bubbles"
    );

    view.record_trade(&Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::new(1_005, 1),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    view.flush_for_test();
    assert_eq!(view.health().aggression_count, 1, "the print was retained");

    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
        &mut (),
    );
    view.flush_for_test();
    let frame = view
        .project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut (),
        )
        .expect("the strip's own frame");
    // The one print reaches the frame twice on purpose: once on the tape,
    // which exists here because the live edge comes from prints rather than
    // from a book nobody is capturing, and once inside the running summary
    // pie of the bar it landed in. What matters to this test is that the
    // clusters exist at all while the bubble layer is off — the strip is
    // reading them.
    assert_eq!(
        frame.projection.aggressions.len(),
        2,
        "the strip reads the clusters the hidden bubbles would have drawn"
    );
    assert!(
        !live_strip::aggression_rows(
            &frame.projection.aggressions,
            900,
            frame.projection.candles_hold_every_print(),
            frame.projection.effective_grouping.bucket_width,
        )
        .is_empty(),
        "and they become histogram rows"
    );

    // Drop the demand and the pipeline closes, exactly as before: nothing
    // keeps running for a surface nobody is showing.
    view.set_projection_demand(false);
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_none()
    );
}

/// The live strip reads volume dots split by their exact bought quantity
/// and filed across their level. At one-tick levels its per-side, per-row
/// totals are the same with dots on and off; at five-tick levels every
/// row is one level, holding exactly what traded inside it and nothing
/// outside it.
#[test]
fn volume_dots_leave_the_live_strip_totals_alone() {
    let strip = |dots: bool, px_per_tick: f64| {
        let mut view = print_pane_on("BTCUSDT");
        view.set_projection_demand(true);
        let before = view.config.clone();
        view.config.volume_dots.enabled = dots;
        view.commit_config_changes(before);
        for (agg_id, timestamp_ms, price, quantity, side) in [
            (1, 1_000, 100_050, 1, quantick_engine::Side::Buy),
            (2, 1_010, 100_050, 2, quantick_engine::Side::Sell),
            (3, 1_020, 100_060, 3, quantick_engine::Side::Sell),
            (4, 1_030, 100_061, 1, quantick_engine::Side::Buy),
            (5, 1_040, 100_072, 4, quantick_engine::Side::Buy),
        ] {
            view.record_trade(&Trade {
                agg_id,
                timestamp_ms,
                price: Decimal::new(price, 3),
                quantity: Decimal::from(quantity),
                side,
            });
        }
        view.flush_for_test();
        // The bar opens as recording starts: a candle dot is its whole
        // bar, and a bar recording started inside is not drawn.
        let bars = [bar(1_000, 1_100)];
        let tick = view.config.price_grouping;
        let geometry = quantick_orderflow::PaneGeometry {
            px_per_bar: 40.0,
            lane_width_px: 200.0,
            lane_window_ms: 4_000,
            height_px: (4.0 / tick.to_f64().unwrap() * px_per_tick) as f32,
            lane_bars: vec![(1_000, 1_100)],
        };
        let project = |view: &mut OrderflowPane<TestThreads>| {
            view.project_visible(
                visible_timeline(&bars),
                true,
                true,
                None,
                (98.0, 102.0),
                Some(geometry.clone()),
                &mut (),
            )
        };
        project(&mut view);
        view.flush_for_test();
        let frame = project(&mut view).expect("the strip's frame");
        let rows = live_strip::aggression_rows(
            &frame.projection.aggressions,
            1_000,
            frame.projection.candles_hold_every_print(),
            frame.projection.effective_grouping.bucket_width,
        );
        (rows, frame.projection.volume_dots, tick)
    };
    let dot_px = 2.0 * f64::from(print_pane_on("BTCUSDT").config.bubbles.max_radius);
    // One tick taller than a dot: one-tick levels.
    let (off, off_dots, tick) = strip(false, dot_px * 2.0);
    let (on, on_dots, _) = strip(true, dot_px * 2.0);
    assert!(!off_dots && on_dots, "dots only when on");
    assert!(!off.is_empty(), "the fixture draws strip rows");
    assert_eq!(on, off, "the same contracts in the same rows");

    // A tick a tenth of a dot: five-tick candle levels, a candle dot
    // being 0.4 of a dot.
    let (coarse, _, _) = strip(true, dot_px / 10.0);
    let level = tick * Decimal::from(5);
    let sum = |rows: &[live_strip::HistogramRow],
               side: fn(&live_strip::HistogramRow) -> Decimal| {
        rows.iter().map(side).sum::<Decimal>()
    };
    assert_eq!(
        sum(&coarse, |row| row.buy),
        sum(&off, |row| row.buy),
        "buys conserved"
    );
    assert_eq!(
        sum(&coarse, |row| row.sell),
        sum(&off, |row| row.sell),
        "sells conserved"
    );
    for row in &coarse {
        assert_eq!(row.price_span, level, "one row per level: {row:?}");
        let inside = |fine: &&live_strip::HistogramRow| {
            fine.price_bucket >= row.price_bucket
                && fine.price_bucket < row.price_bucket + row.price_span
        };
        let traded: Vec<_> = off.iter().filter(inside).collect();
        assert_eq!(
            (row.buy, row.sell),
            (
                traded.iter().map(|fine| fine.buy).sum(),
                traded.iter().map(|fine| fine.sell).sum()
            ),
            "a level holds what traded inside it and nothing else: {row:?}"
        );
    }
}

/// With volume dots on, the automatic tape the chart draws is 15 s at zoom
/// 1 whatever the bars on screen, and the control snapshot reads that
/// window.
#[test]
fn volume_dots_draw_a_fixed_tape() {
    let mut view = print_pane_on("BTCUSDT");
    view.config.volume_dots.enabled = false;
    view.commit_config_changes(HeatmapConfig::default());
    let short = [bar(0, 1_000), bar(1_000, 2_000)];
    let long = [bar(0, 60_000), bar(60_000, 120_000)];
    let (off_short, off_long) = (
        view.live_lane_window_ms(&short),
        view.live_lane_window_ms(&long),
    );
    let before = view.config.clone();
    view.config.volume_dots.enabled = true;
    view.commit_config_changes(before);
    assert_eq!(view.live_lane_window_ms(&short), 15_000);
    assert_eq!(view.live_lane_window_ms(&long), 15_000);
    assert_eq!(
        view.cached_config().lane_window(),
        quantick_orderflow::LaneWindow::Fixed { ms: 15_000 }
    );
    let before = view.config.clone();
    view.config.volume_dots.enabled = false;
    view.commit_config_changes(before);
    assert_eq!(view.live_lane_window_ms(&short), off_short);
    assert_eq!(view.live_lane_window_ms(&long), off_long);
}

/// Moving the candles' price axis is a view change, never a setting: the
/// dots' levels and sizes are chosen per frame, so a refit sends no
/// configuration round trip that would rebuild and resize the tape.
#[test]
fn a_candle_price_refit_never_touches_the_config() {
    let mut view = pane_on("BTCUSDT");
    view.set_projection_demand(true);
    let before = view.config.clone();
    view.config.volume_dots.enabled = true;
    view.commit_config_changes(before);
    for agg_id in 0..400_u64 {
        let step = i64::try_from(agg_id).unwrap();
        view.record_trade(&Trade {
            agg_id,
            timestamp_ms: 1_000 + step * 1_000,
            price: Decimal::new(100_000 + (step % 40) * 10, 3),
            quantity: Decimal::from(1 + agg_id % 7),
            side: if agg_id % 2 == 0 {
                quantick_engine::Side::Buy
            } else {
                quantick_engine::Side::Sell
            },
        });
    }
    view.flush_for_test();
    let settled = view.config.clone();
    let bars = [bar(1_000, 200_000), bar(200_000, 401_000)];
    for price_range in [(98.0, 102.0), (99.5, 100.5), (90.0, 110.0)] {
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            price_range,
            Some(quantick_orderflow::PaneGeometry {
                px_per_bar: 40.0,
                lane_width_px: 200.0,
                lane_window_ms: 15_000,
                height_px: 400.0,
                lane_bars: vec![(1_000, 200_000), (200_000, 401_000)],
            }),
            &mut (),
        );
        view.flush_for_test();
        assert_eq!(view.config, settled, "a refit to {price_range:?}");
    }
}

#[test]
fn disabling_capture_drops_the_published_frame() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
        &mut (),
    );
    view.flush_for_test();
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_some()
    );

    // Capture stops. The tape is still drawing prints, and prints do not
    // come from the book — so the frame it reads must survive, carrying
    // aggressions and no depth. Blanking it here would take a live surface
    // down with a recorder nobody was watching.
    view.set_enabled(false, 11);
    view.flush_for_test();
    assert!(
        view.cached_config().lane_aggressions_visible(),
        "the tape was never asked to stop"
    );
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_some()
    );

    // With the tape off as well nobody is reading, and the frame goes.
    view.switch_layer(OrderflowSwitch::Tape, false);
    assert!(
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
            &mut ()
        )
        .is_none()
    );
    view.flush_for_test();
    assert!(view.published.frame.is_none());
}

#[test]
fn auto_base_from_live_data_is_adopted_by_the_ui_mirror() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 1);
    view.handle_depth_event(DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation: 1,
        observed_at_ms: 1_100,
        effective_at_ms: 1_000,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(64_999), Decimal::from(2)).unwrap()],
            vec![BookLevel::new(Decimal::from(65_001), Decimal::from(3)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    });
    view.flush_for_test();
    assert_eq!(view.config.price_grouping, Decimal::from(1));
    assert_eq!(view.capture_grouping.draft(), 1.0);
}

#[test]
fn staged_grouping_change_survives_until_accept_and_rolls_back_on_reject() {
    let mut view = pane_on("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    view.flush_for_test();
    let original = view.published.base_price_grouping;

    let staged = Decimal::new(5, 1);
    assert!(view.stage_capture_grouping_for_test(staged));
    // Engine untouched while staged.
    assert_eq!(view.base_capture_grouping_for_test(), original);
    assert_eq!(view.health().active_levels, 2);

    view.reject_capture_grouping_restart("command_channel_full");
    assert_eq!(view.config.price_grouping, original);
    assert_eq!(view.base_capture_grouping_for_test(), original);

    // Stage again, accept: the engine resets to the new bucket.
    assert!(view.stage_capture_grouping_for_test(staged));
    view.accept_capture_grouping_restart(20);
    assert_eq!(view.base_capture_grouping_for_test(), staged);
    assert_eq!(view.health().active_levels, 0);
    assert_eq!(view.health().status, "connecting");
}

/// A new market starts with no hold and no stand-down from the last one.
#[test]
fn a_symbol_change_forgets_the_markets_hold_and_the_hands_stand_down() {
    use quantick_chart::connection_state::{ConnectionState, ConnectionTracker, Link};
    use quantick_orderflow::LaneFold;

    let mut view = pane_on("BTCUSDT");
    let quiet = ConnectionState {
        link: Link::Quiet,
        ..ConnectionTracker::new().state()
    };
    view.observe_market(quiet);
    assert!(view.cached_config().live_lane.market_held());
    view.reset_for_symbol("NEXT");
    let hold = view.cached_config().live_lane.market_hold;
    assert!(!hold.held && !hold.closed_spell, "no hold carried");

    view.observe_market(quiet);
    assert!(view.set_lane_fold(LaneFold::Open));
    assert!(view.cached_config().live_lane.market_hold.stood_down);
    view.reset_for_symbol("AFTER");
    assert!(!view.cached_config().live_lane.market_hold.stood_down);
    view.observe_market(quiet);
    assert!(
        view.cached_config().live_lane.market_held(),
        "the new market's own closed spell folds"
    );
}

/// A reopened chart's backfill is the day so far: every print of it becomes a bubble, and the
/// default retention keeps a whole B3 futures day (09:00 to 18:25).
#[test]
fn a_whole_day_of_history_reaches_the_bubbles_and_stays() {
    let mut view = pane_on("WINZ26");
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    let minutes = 9 * 60 + 25;
    let day: Vec<Trade> = (0..=minutes)
        .map(|minute| Trade {
            agg_id: minute,
            timestamp_ms: i64::try_from(minute).expect("fits") * 60_000,
            price: Decimal::from(131_500),
            quantity: Decimal::ONE,
            side: quantick_engine::Side::Buy,
        })
        .collect();
    view.record_history(&day);
    view.record_history(&[]);
    view.flush_for_test();
    assert_eq!(view.health().aggression_count, day.len());
}

/// The heatmap lamp reads the switch, not the capture. While capture is off
/// (the first seconds of every launch, or a source with no book) the map is
/// rightly undrawn, but a lamp that read that would show dark, and a trader
/// pressing a dark button switches off the layer they were reaching for.
#[test]
fn the_depth_switch_reads_on_while_capture_is_off() {
    let quantick_layers::LayerSource::Orderflow(lamp) =
        quantick_layers::ChartLayer::Heatmap.0.source
    else {
        panic!("the heatmap lamp reads an order-flow switch");
    };
    assert_eq!(lamp, OrderflowSwitch::Depth);
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.switch_layer(OrderflowSwitch::Depth, true);
    view.set_enabled(false, 0);
    assert!(
        !view.depth_visible(),
        "the renderer is right to draw nothing; this test is about the lamp"
    );
    assert!(view.cached_config().show_depth, "the switch itself is on");
    assert!(
        quantick_chart::orderflow_layers::switch_on(&view.config, lamp),
        "the lamp reads the switch, so it stays lit while capture catches up"
    );
    view.switch_layer(OrderflowSwitch::Depth, false);
    assert!(
        !quantick_chart::orderflow_layers::switch_on(&view.config, lamp),
        "switched off is the only way it darkens"
    );
}

/// Bubbles are a display choice: switching them leaves a running capture
/// alone, and hiding the book leaves the bubbles on.
#[test]
fn the_bubble_and_book_switches_leave_capture_and_each_other_alone() {
    let mut view = pane_on("BTCUSDT");
    view.config.enabled = true;
    view.switch_layer(OrderflowSwitch::Depth, true);
    view.switch_layer(OrderflowSwitch::Bubbles, true);
    for on in [false, true] {
        view.switch_layer(OrderflowSwitch::Bubbles, on);
        assert_eq!(view.cached_config().show_aggressions, on);
        assert!(view.enabled(), "bubbles {on}: capture keeps running");
    }
    view.switch_layer(OrderflowSwitch::Depth, false);
    assert!(
        view.cached_config().show_aggressions,
        "hiding the book must not stop the bubbles"
    );
    assert!(view.enabled(), "and hiding it never stops its recorder");
}

/// The heat reads in the colours the trader chose, else in the profile the
/// tab states, whatever profile a panel edit, a draft or a worn look carries:
/// the book never flips to other cuts and back between frames.
#[test]
fn the_chosen_colours_outrank_the_profile_the_tab_states() {
    use quantick_orderflow::HeatColours;
    use quantick_orderflow::heat_profile::{BLUISH_HEAT_PROFILE, OWN_RAMP_HEAT_PROFILE};
    let mut view = pane_on("BTCUSDT");
    assert_eq!(view.config.heat_profile, BLUISH_HEAT_PROFILE, "the default");
    view.set_heat_profile(OWN_RAMP_HEAT_PROFILE);
    assert_eq!(view.config.heat_profile, OWN_RAMP_HEAT_PROFILE);
    view.edit_config_for_test(|config| {
        config.show_depth = !config.show_depth;
        config.heat_profile = BLUISH_HEAT_PROFILE;
    });
    assert_eq!(view.config.heat_profile, OWN_RAMP_HEAT_PROFILE);

    assert!(view.edit_config(|config| config.heat_colours = Some(HeatColours::Bluish)));
    assert_eq!(view.config.heat_profile, BLUISH_HEAT_PROFILE);
    view.set_heat_profile(OWN_RAMP_HEAT_PROFILE);
    assert_eq!(view.config.heat_profile, BLUISH_HEAT_PROFILE, "his choice");

    view.edit_panel(|panel| panel.reset_l2_visuals());
    assert_eq!(view.config.heat_colours, None);
    assert_eq!(view.config.heat_profile, OWN_RAMP_HEAT_PROFILE);
}

/// One pick in, one pick out: Black and white and back to the colours before
/// leaves every other setting of the pane as it was.
#[test]
fn a_colour_picked_and_picked_back_changes_nothing_else() {
    use quantick_orderflow::HeatColours;
    let mut view = pane_on("BTCUSDT");
    assert!(view.edit_config(|config| config.heat_colours = Some(HeatColours::Bluish)));
    let before = view.config.clone();
    assert!(view.edit_config(|config| config.heat_colours = Some(HeatColours::BlackAndWhite)));
    let between = view.config.clone();
    assert_eq!(between.heat_profile, HeatColours::BlackAndWhite.profile());
    let other = quantick_orderflow::HeatmapConfig {
        heat_colours: before.heat_colours,
        heat_profile: before.heat_profile,
        ..between
    };
    assert_eq!(other, before, "only the colours moved");
    assert!(view.edit_config(|config| config.heat_colours = Some(HeatColours::Bluish)));
    assert_eq!(view.config, before);
}

/// A new market keeps no heat of the last one: bars of the same timeframe
/// share their opens, so a kept tile would land on the new market's bar.
#[test]
fn a_symbol_change_forgets_the_heat_kept_for_a_fast_drag() {
    use quantick_orderflow::kept_screen::PaintAsk;
    use quantick_orderflow::projection::HeatTile;
    use quantick_orderflow::{DisplayGrouping, EffectiveGrouping, HeatmapProjection};
    use std::sync::Arc;

    let mut view = pane_on("BTCUSDT");
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    projection.tiles = Arc::new(vec![HeatTile {
        slot: (0.0, 0.5),
        stretch: 1.0,
        summary: false,
        cells: Arc::default(),
    }]);
    let frame = Arc::new(VisibleOrderflow {
        on_newest_bar: false,
        opens: [0, 1_000].into(),
        ..VisibleOrderflow::fixture(Arc::new(projection), 2)
    });
    let ask = || PaintAsk {
        first_slot: 0,
        opens: [0, 1_000],
        bucket: Decimal::ONE,
        axis: (0.0, 1.0),
    };
    let stays = |view: &mut OrderflowPane<TestThreads>| view.kept.open_paint(ask(), None).is_some();
    view.kept.open_paint(ask(), Some(&frame));
    assert!(
        stays(&mut view),
        "the bar stays while the worker owes a frame"
    );
    view.reset_for_symbol("NEXT");
    assert!(!stays(&mut view), "nothing kept for the next market");
}

/// The WIN preset keeps its candles beside a tape whose divider still
/// moves; tape only keeps the whole canvas and no divider.
#[test]
fn the_mini_index_preset_keeps_candles_beside_a_resizable_native_tape() {
    let mut view = pane_on("WINV26");
    let before = view.config.clone();
    assert!(view.apply_preset("mini index regions"));
    view.commit_config_changes(before);
    assert!(view.config.native_tape() && !view.config.tape_only());
    let share = view.config.live_lane.width_share;
    assert!((view.lane_width_px(1_000.0) - share * 1_000.0).abs() < 0.5);
    view.resize_live_lane(-100.0, 1_000.0);
    assert!(
        (view.lane_width_px(1_000.0) - (share * 1_000.0 + 100.0)).abs() < 0.5,
        "dragging the divider left gives the tape more room"
    );
    assert!(view.config.native_tape(), "and keeps it native");
    let before = view.config.clone();
    view.config.live_lane.tape_only = true;
    view.commit_config_changes(before);
    view.release_lane_drag();
    view.resize_live_lane(-100.0, 1_000.0);
    assert_eq!(
        view.lane_width_px(1_000.0),
        1_000.0,
        "a hand on tape only's rail, toward its own edge, moves nothing"
    );
}

/// Beside a native tape the candles key no mark of their own: their volume
/// dots are drawn from the bars' footprints. The live strip still owes the
/// forming candle's whole aggression, so it reads that footprint — every
/// contract the candle traded, on its side, and nothing from the closed ones.
#[test]
fn the_live_strip_shows_the_forming_candle_beside_a_native_tape() {
    use quantick_engine::Side;
    use quantick_orderflow::projection::PaneGeometry;
    let mut view = pane_on("WINV26");
    let before = view.config.clone();
    assert!(view.apply_preset("mini index regions"));
    view.config.live_lane.tape_only = false;
    view.config.live_lane.native_tape = true;
    view.commit_config_changes(before);
    view.set_live_lane_window(LaneWindow::Fixed { ms: 15_000 });
    assert!(view.config.native_tape() && !view.config.tape_only());
    view.set_projection_demand(true);
    let mut ladder = quantick_engine::FootprintBuilder::new(
        view.config.price_grouping,
        quantick_engine::DEFAULT_LEVEL_CAP,
    );
    let mut closed = Vec::new();
    let mut forming: Option<Bar> = None;
    for index in 0..14_u32 {
        let trade = Trade {
            agg_id: u64::from(index) + 1,
            timestamp_ms: 1_000 + i64::from(index) * 870,
            price: Decimal::from(100 + i64::from(index % 5) * 2 - 4),
            quantity: Decimal::from(1 + index % 4),
            side: if index % 3 == 0 {
                Side::Sell
            } else {
                Side::Buy
            },
        };
        view.record_trade(&trade);
        match forming.as_mut() {
            Some(bar) if bar.trade_count < 5 => bar.extend(&trade),
            _ => {
                closed.extend(forming.take());
                let _ = ladder.close();
                forming = Some(Bar::opened_by(&trade));
            }
        }
        ladder.push(&trade);
    }
    let forming = forming.expect("a forming candle");
    view.set_replay_clock_at(13_000, Some(forming.close_time), None);
    let lane_bars: Vec<_> = closed
        .iter()
        .chain([&forming])
        .map(|bar| (bar.open_time, bar.close_time))
        .collect();
    let ask = |view: &mut OrderflowPane<TestThreads>| {
        view.project_visible(
            VisibleBarTimeline::new(1, 0, &closed, Some(&forming)),
            true,
            true,
            Some(3_000),
            (90.0, 115.0),
            Some(PaneGeometry {
                px_per_bar: 40.0,
                lane_width_px: 600.0,
                lane_window_ms: 15_000,
                height_px: 400.0,
                lane_bars: lane_bars.clone(),
            }),
            &mut (),
        )
    };
    let _ = ask(&mut view);
    view.flush_for_test();
    let _ = ask(&mut view);

    let rows = view.live_strip_rows(Some(forming.open_time), ladder.partial());
    assert!(!rows.is_empty(), "the strip draws the forming candle");
    let buy: Decimal = rows.iter().map(|row| row.buy).sum();
    let sell: Decimal = rows.iter().map(|row| row.sell).sum();
    assert_eq!(
        (buy, sell),
        (forming.buy_volume, forming.sell_volume),
        "every contract of the forming candle, on its side: {rows:?}"
    );
}
