use super::*;

#[test]
fn a_zoom_reset_returns_to_the_spacing_the_pane_opened_on() {
    let mut viewport = Viewport::new();
    viewport.zoom(4.0);
    viewport.reset_zoom();
    assert_eq!(viewport.px_per_bar(), DEFAULT_PX_PER_BAR);
    viewport.open_at_px_per_bar(1_000.0);
    assert_eq!(
        viewport.px_per_bar(),
        MAX_CANDLE_WIDTH,
        "the gesture's clamp"
    );
    viewport.zoom(0.25);
    viewport.set_px_per_bar(20.0);
    viewport.reset_zoom();
    assert_eq!(
        viewport.px_per_bar(),
        MAX_CANDLE_WIDTH,
        "a zoom is not where the pane opened"
    );
    viewport.open_at_px_per_bar(f32::NAN);
    viewport.reset_zoom();
    assert_eq!(viewport.px_per_bar(), MAX_CANDLE_WIDTH);
}

/// The whole reason [`Viewport::slot_of`] rounds.
///
/// A candle occupies its slot centred on [`Viewport::x_center`], so the
/// left half of every candle reads as `i - something` and truncating names
/// the candle to its *left*. Half the pixels of every candle on the chart
/// answered with the wrong bar — which the axis compass would have
/// inherited, and the candle magnet already had.
#[test]
fn every_pixel_of_a_candle_names_that_candle() {
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(20.0);
    let (right, total) = (1000.0_f32, 300_usize);
    let width = viewport.candle_width();
    for slot in [10_usize, 150, 299] {
        let centre = viewport.x_center(slot, right, total);
        for (where_on_the_candle, x) in [
            ("left edge", centre - width / 2.0 + 0.01),
            ("centre", centre),
            ("right edge", centre + width / 2.0 - 0.01),
        ] {
            assert_eq!(
                viewport.slot_at_x(x, right, total),
                Some(slot),
                "the {where_on_the_candle} of candle {slot} is candle {slot}"
            );
        }
    }
}

/// Off either end there is no bar, and the answer says so rather than
/// clamping onto the nearest one: a compass that named the newest candle
/// while the pointer sat in the empty margin past it would put a time on
/// a place where nothing happened.
#[test]
fn there_is_no_slot_off_the_ends_of_the_tape() {
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(20.0);
    let (right, total) = (1000.0_f32, 300_usize);
    // Past the newest bar: the projection margin, where traders draw.
    assert_eq!(viewport.slot_at_x(right + 40.0, right, total), None);
    // And left of the oldest.
    let oldest = viewport.x_center(0, right, total);
    assert_eq!(viewport.slot_at_x(oldest - 40.0, right, total), None);
    assert_eq!(Viewport::slot_of(f32::NAN), None, "not a position at all");
    assert_eq!(Viewport::slot_of(-3.0), None, "before the first bar");
}

/// The other producer's convention, and the one a rounding rule silently
/// breaks: `PaneSeriesRead::slot_of_time` writes a time-derived anchor at the
/// slot's far edge, `i + 0.5`. Nearest-rounding sends it to `i + 1`, so
/// every drawing re-anchored across a timeframe switch would resolve one
/// bar late and claim the next candle's instant — with nothing on screen
/// saying so.
#[test]
fn an_anchor_written_at_a_slots_far_edge_still_names_that_slot() {
    for slot in [0_usize, 1, 47, 1_000] {
        #[allow(clippy::cast_precision_loss)]
        let written = slot as f32 + 0.5;
        assert_eq!(
            Viewport::slot_of(written),
            Some(slot),
            "an anchor written at {written} is bar {slot}"
        );
    }
    // And the interval is half-open at the bottom, so the two rules meet
    // without overlapping: one boundary, one bar.
    assert_eq!(Viewport::slot_of(0.5), Some(0));
    assert_eq!(Viewport::slot_of(0.51), Some(1));
}

#[test]
fn new_follows_live() {
    let v = Viewport::new();
    assert!(v.follows_live());
    assert_eq!(v.right_edge_bar(500), 499.0);
}

#[test]
fn center_on_bar_puts_the_target_mid_window() {
    let mut v = Viewport::new();
    // 100 bars visible in an 800 px window at 8 px per candle.
    v.center_on_bar(200.0, 800.0, 500);
    assert!(!v.follows_live());
    assert_eq!(v.right_edge_bar(500), 250.0);

    // Centring near the newest bar lands on the live edge and follows.
    v.center_on_bar(499.0, 800.0, 500);
    assert!(v.follows_live());
}

/// The scripted width obeys the gesture's own clamp, and the ceiling it
/// reaches is the footprint's Detailed budget — the reason it rose to 160.
#[test]
#[allow(clippy::assertions_on_constants)] // the ceiling itself is the claim
fn scripted_candle_width_shares_the_gestures_clamp() {
    let mut v = Viewport::new();
    v.set_px_per_bar(1000.0);
    assert!((v.px_per_bar() - MAX_CANDLE_WIDTH).abs() < 0.001);
    v.set_px_per_bar(0.01);
    assert!((v.px_per_bar() - MIN_PX_PER_BAR).abs() < 0.001);
    v.set_px_per_bar(f32::NAN);
    assert!((v.px_per_bar() - MIN_PX_PER_BAR).abs() < 0.001);
    assert!(MAX_CANDLE_WIDTH >= 160.0);
}

#[test]
fn zoom_clamps_candle_width() {
    let mut v = Viewport::new();
    for _ in 0..100 {
        v.zoom(2.0);
    }
    assert!((v.px_per_bar() - MAX_CANDLE_WIDTH).abs() < 0.001);
    for _ in 0..100 {
        v.zoom(0.5);
    }
    assert!((v.px_per_bar() - MIN_PX_PER_BAR).abs() < 0.001);
}

#[test]
fn x_centres_are_one_candle_apart_and_newest_is_near_the_right() {
    let v = Viewport::new(); // candle_width 8, following
    let right = 1000.0;
    // Newest bar (index 9 of 10) sits half a candle in from the right edge.
    assert!((v.x_center(9, right, 10) - (right - 4.0)).abs() < 0.001);
    // Adjacent bars are one candle_width apart.
    let a = v.x_center(5, right, 10);
    let b = v.x_center(6, right, 10);
    assert!((b - a - v.candle_width()).abs() < 0.001);
}

#[test]
fn fractional_positions_map_to_candle_edges() {
    let v = Viewport::new();
    let right = 1000.0;
    let center = v.x_center(5, right, 10);
    let left = v.x_at_bar_position(4.5, right, 10);
    let right_edge = v.x_at_bar_position(5.5, right, 10);
    assert!((center - left - v.candle_width() / 2.0).abs() < 0.001);
    assert!((right_edge - center - v.candle_width() / 2.0).abs() < 0.001);
}

#[test]
fn dragging_right_reveals_the_past_even_with_few_bars() {
    let mut v = Viewport::new();
    // 10 bars. Drag right by 24px (= 3 candles at width 8): right edge moves
    // back 3 bars, so the newest is no longer at the edge.
    v.pan_pixels(24.0, 10);
    assert!(!v.follows_live());
    assert!((v.right_edge_bar(10) - (9.0 - 3.0)).abs() < 0.001);
}

/// A drag arrives as a stream of small per-frame deltas, and every one of
/// them has to count — at every zoom, and at every speed.
///
/// This is the defect the latch exists for. While the right edge was a
/// float plus a `follow` boolean re-derived from "did it land near the
/// newest bar", every per-frame delta smaller than that distance was
/// written and then answered over by the newest bar on the next read: the
/// gesture could not accumulate and the chart sat welded to the live edge.
/// Half a bar slot made it bite past ~30 px per candle — the zoom the
/// footprint ladder is read at, which is why it surfaced when that layer
/// landed — and a fixed pixel distance merely moved the dead zone to the
/// slow drags and the zoomed-out end instead.
///
/// So the probes are deliberately hostile: the slowest deliberate drag
/// anyone performs (one pixel a frame) at both ends of the zoom range.
#[test]
fn a_drag_accumulates_at_every_zoom_and_every_speed() {
    for zoom in [MIN_PX_PER_BAR, DEFAULT_PX_PER_BAR, 68.0, MAX_CANDLE_WIDTH] {
        for per_frame in [1.0_f32, 1.5, 2.0, 10.0] {
            // Long enough that the drag never reaches the oldest bar: the
            // past end stops there by design, and a test that hits the
            // wall measures the wall instead of the gesture.
            const TOTAL: usize = 4_000;
            const FRAMES: usize = 30;
            let mut v = Viewport::new();
            v.set_px_per_bar(zoom);
            let newest = (TOTAL - 1) as f32;
            for _ in 0..FRAMES {
                v.pan_pixels(per_frame, TOTAL);
                // The real loop clamps between frames; a test that skips
                // it cannot see a regression living in that interaction.
                v.clamp_to_window(800.0, TOTAL);
            }
            let want = per_frame * FRAMES as f32;
            let moved = (newest - v.right_edge_bar(TOTAL)) * zoom;
            assert!(
                !v.follows_live(),
                "zoom {zoom}, {per_frame} px/frame: the drag left the view following"
            );
            assert!(
                (moved - want).abs() < 0.5,
                "zoom {zoom}, {per_frame} px/frame: wanted {want} px, moved {moved}"
            );
        }
    }
}

/// Coming back to the live edge hands control back; pushing past it into
/// the projection margin does not, because that is a place a trader means
/// to be.
#[test]
fn the_live_edge_is_reached_exactly_and_the_margin_is_kept() {
    for zoom in [MIN_PX_PER_BAR, DEFAULT_PX_PER_BAR, MAX_CANDLE_WIDTH] {
        const TOTAL: usize = 200;
        let mut v = Viewport::new();
        v.set_px_per_bar(zoom);
        // Out into the past, then back one pixel short of the edge.
        v.pan_pixels(100.0, TOTAL);
        assert!(
            !v.follows_live(),
            "zoom {zoom}: the drag did not leave live"
        );
        v.pan_pixels(-99.0, TOTAL);
        assert!(
            !v.follows_live(),
            "zoom {zoom}: a pixel short of the edge already counted as live"
        );
        // Closing that pixel hands control back, at any zoom.
        v.pan_pixels(-1.0, TOTAL);
        assert!(
            v.follows_live(),
            "zoom {zoom}: back at the edge, not following"
        );
        // And pushing on from there keeps the margin instead of snapping.
        v.pan_pixels(-50.0, TOTAL);
        assert!(
            !v.follows_live(),
            "zoom {zoom}: the projection margin snapped back to live"
        );
    }
}

/// Zoom must not discard where the trader put the edge.
///
/// With `follow` derived from a pixel distance, a small pan at low zoom
/// counted as live, and zooming in then threw a quarter-screen offset away
/// in silence — the state was a conclusion about the zoom rather than a
/// record of the gesture.
#[test]
fn the_edge_survives_a_zoom_change() {
    const TOTAL: usize = 200;
    let mut v = Viewport::new();
    v.set_px_per_bar(MIN_PX_PER_BAR);
    v.pan_pixels(2.0, TOTAL);
    let parked = v.right_edge_bar(TOTAL);
    assert!(!v.follows_live(), "a two-pixel drag was discarded");
    v.set_px_per_bar(MAX_CANDLE_WIDTH);
    assert!(!v.follows_live(), "zooming in resumed following on its own");
    assert!(
        (v.right_edge_bar(TOTAL) - parked).abs() < f32::EPSILON,
        "zooming moved the edge"
    );
}

#[test]
fn dragging_back_to_the_edge_resumes_following() {
    let mut v = Viewport::new();
    v.pan_pixels(24.0, 10);
    assert!(!v.follows_live());
    v.pan_pixels(-24.0, 10); // drag left back toward the present
    assert!(v.follows_live());
}

/// Pushed as far left as it goes, four fifths of the window is empty canvas
/// to project a channel or a Fibonacci extension into — and the last fifth
/// still holds candles, so the price axis is still scaled to the move being
/// projected from.
#[test]
fn pushing_left_clears_most_of_the_window_and_keeps_the_rest_readable() {
    let mut v = Viewport::new(); // 8 px per candle
    let window = 800.0; // 100 bars across
    v.pan_pixels(-10_000.0, 100);
    v.clamp_to_window(window, 100);
    assert!(!v.follows_live());
    let edge = v.right_edge_bar(100);
    assert!((edge - (99.0 + 80.0)).abs() < 0.001, "edge = {edge}");
    // The same statement in pixels: the newest bar sits a fifth of the way
    // in from the left, and everything right of it is empty.
    let x = v.x_center(99, window, 100);
    assert!(
        (x - window * 0.2).abs() < 8.0,
        "newest bar a fifth in: {x} of {window}"
    );
    // Which means bars are still on screen to scale the price axis by.
    let (start, end) = v.visible_range(window, 100);
    assert!(end - start >= 15, "candles left in view: {}", end - start);
}

/// The margin is derived from the window, so it is worth the same *screen*
/// at every zoom. The fixed 40-slot margin it replaces was worth two thirds
/// of a screen zoomed out and a fifth of one zoomed in.
#[test]
fn the_projection_margin_scales_with_the_window() {
    let mut v = Viewport::new();
    let zoomed_out = v.projection_margin_bars(1600.0);
    v.set_px_per_bar(32.0);
    let zoomed_in = v.projection_margin_bars(1600.0);
    // Both come to the same four fifths of a screen of empty canvas.
    assert!((zoomed_out * 8.0 - 1600.0 * 0.8).abs() < 0.001);
    assert!((zoomed_in * 32.0 - 1600.0 * 0.8).abs() < 0.001);
}

/// The regression the per-frame clamp exists for: the same margin in *bars*
/// is a wider margin in pixels once the candles grow, so zooming in while
/// pushed fully left used to walk the series off the left of the screen.
#[test]
fn zooming_in_while_pushed_left_keeps_the_candles_on_screen() {
    let mut v = Viewport::new();
    v.pan_pixels(-10_000.0, 10);
    v.clamp_to_window(800.0, 10);
    v.zoom(4.0); // 32 px per candle: 25 bars across, not 100
    v.clamp_to_window(800.0, 10);
    let edge = v.right_edge_bar(10);
    assert!((edge - (9.0 + 20.0)).abs() < 0.001, "edge = {edge}");
    let x = v.x_center(9, 800.0, 10);
    assert!(
        (0.0..=800.0).contains(&x),
        "newest bar still on screen: {x}"
    );
}

#[test]
fn clamping_leaves_a_following_view_alone() {
    let mut v = Viewport::new();
    v.clamp_to_window(800.0, 10);
    assert!(v.follows_live());
    assert_eq!(v.right_edge_bar(10), 9.0);
}

/// The law the x axis answers to: one bar, one candle, at every zoom.
/// A trader enters on a single bar of their rule — a candle that could
/// stand for several would make every candle untrustworthy somewhere.
#[test]
fn one_bar_is_one_candle_at_every_zoom() {
    let mut v = Viewport::new();
    let mut px = MAX_CANDLE_WIDTH;
    while px >= MIN_PX_PER_BAR {
        v.set_px_per_bar(px);
        assert!(
            (v.candle_width() - v.px_per_bar()).abs() < f32::EPSILON,
            "at {px} px per bar"
        );
        px *= 0.9;
    }
}

/// The zoom-out floor is one pixel per bar — each bar still owns its own
/// pixel column, so the squeeze doubles what the old 2 px floor showed
/// without a single bar merged to pay for it.
#[test]
fn the_squeeze_reaches_one_pixel_per_bar_and_stops() {
    let mut v = Viewport::new();
    for _ in 0..100 {
        v.zoom(0.9);
    }
    assert!((v.px_per_bar() - MIN_PX_PER_BAR).abs() < 0.001);
    let (start, end) = v.visible_range(1600.0, 100_000);
    assert!(end - start >= 1600, "a 1600 px window holds 1600 bars");
}

/// Placing a drawing and drawing it are one projection read in both
/// directions, at every zoom the chart reaches.
#[test]
fn x_and_bar_are_inverses_at_every_zoom() {
    for px in [8.0_f32, 2.0, MIN_PX_PER_BAR] {
        let mut v = Viewport::new();
        v.set_px_per_bar(px);
        for bar in [0.0_f32, 12.5, 99.0] {
            let x = v.x_at_bar_position(bar, 1000.0, 200);
            let back = v.bar_at_x(x, 1000.0, 200);
            assert!((back - bar).abs() < 0.01, "px {px}, bar {bar}: got {back}");
        }
    }
}

/// A window with no usable width is mid-layout, not a decision to take the
/// gesture away: the margin falls back to a floor rather than to zero.
#[test]
fn a_window_with_no_width_still_leaves_room_to_pan_into() {
    for window in [0.0, -50.0, f32::NAN, f32::INFINITY] {
        let mut v = Viewport::new();
        v.pan_pixels(-10_000.0, 10);
        v.clamp_to_window(window, 10);
        let edge = v.right_edge_bar(10);
        assert!(
            (edge - (9.0 + MIN_PROJECTION_BARS)).abs() < 0.001,
            "window {window}: edge = {edge}"
        );
    }
}

#[test]
fn visible_range_follows_the_newest() {
    let v = Viewport::new(); // width 8
    // 1000 bars, chart 800px wide => ~100 bars across, ending at the newest.
    let (start, end) = v.visible_range(800.0, 1000);
    assert_eq!(end, 1000);
    // ~100 bars across (800px / 8px), generous by about a bar at the left.
    assert!(
        start < end && (898..=900).contains(&start),
        "start = {start}"
    );
}

#[test]
fn shift_right_edge_keeps_the_history_view_steady() {
    let mut v = Viewport::new();
    v.pan_pixels(24.0, 10); // leave follow; right edge at bar 6 of 10
    let before = v.right_edge_bar(10);
    v.shift_right_edge(100); // 100 older bars prepended (total now 110)
    assert!(!v.follows_live());
    assert!((v.right_edge_bar(110) - (before + 100.0)).abs() < 0.001);
}

#[test]
fn shift_right_edge_is_a_noop_while_following() {
    let mut v = Viewport::new(); // follows the newest
    v.shift_right_edge(100);
    assert!(v.follows_live());
    assert_eq!(v.right_edge_bar(110), 109.0);
}

/// The regression: a rebuild that shortens the series must not leave the
/// window past the end of the data, where nothing is drawn at all.
#[test]
fn reanchoring_a_shortened_series_keeps_bars_on_screen() {
    let mut v = Viewport::new();
    v.pan_pixels(8_000.0, 3_000); // deep into the history of a long series
    assert!(!v.follows_live());
    assert!(v.visible_range(800.0, 40).0 >= v.visible_range(800.0, 40).1);

    // The rebuild left 40 bars, and bar 12 is the same market time.
    v.reanchor(Some(12), 40);
    let (start, end) = v.visible_range(800.0, 40);
    assert!(start < end, "the window must hold bars again");
    assert!((v.right_edge_bar(40) - 12.0).abs() < 0.001);
}

#[test]
fn reanchoring_without_an_anchor_returns_to_the_live_edge() {
    let mut v = Viewport::new();
    v.pan_pixels(8_000.0, 3_000);
    v.reanchor(None, 40);
    assert!(v.follows_live());
    assert_eq!(v.right_edge_bar(40), 39.0);
}

#[test]
fn reanchoring_onto_the_newest_bar_resumes_following() {
    let mut v = Viewport::new();
    v.pan_pixels(80.0, 3_000);
    v.reanchor(Some(39), 40);
    assert!(v.follows_live(), "the edge is the live edge again");
}

#[test]
fn reanchoring_never_lands_outside_the_new_series() {
    let mut v = Viewport::new();
    v.pan_pixels(80.0, 3_000);
    // An anchor past the end (a rebuild that shrank the series harder than
    // the caller's index knew) still lands on a bar.
    v.reanchor(Some(9_999), 40);
    assert!(v.right_edge_bar(40) <= 39.0);
    // And an empty series has nothing to anchor to.
    v.pan_pixels(80.0, 40);
    v.reanchor(Some(3), 0);
    assert!(v.follows_live());
}

#[test]
fn reanchoring_leaves_a_following_view_alone() {
    let mut v = Viewport::new();
    v.reanchor(Some(3), 40);
    assert!(v.follows_live(), "following already means the newest bar");
    assert_eq!(v.right_edge_bar(40), 39.0);
}

#[test]
fn snap_to_live_resumes_following() {
    let mut v = Viewport::new();
    v.pan_pixels(50.0, 500);
    assert!(!v.follows_live());
    v.snap_to_live();
    assert!(v.follows_live());
}

/// The viewport is the candles' pane and nothing else: the live lane is a
/// band beside it, so no pan or zoom here can move, shrink or empty it.
#[test]
fn the_viewport_reserves_nothing_for_the_live_lane() {
    let mut v = Viewport::new();
    assert_eq!(v.right_edge_bar(10), 9.0);
    v.pan_pixels(24.0, 10); // three candles into history
    assert!(!v.follows_live());
    v.pan_pixels(-24.0, 10);
    assert!(v.follows_live());
    assert_eq!(v.right_edge_bar(10), 9.0, "the newest bar is the edge");
}

/// The empty-canvas double click from max zoom-in: back to the live edge
/// at an overview spacing, never left on the close-up.
#[test]
fn the_live_overview_from_max_zoom_in_caps_the_spacing() {
    let mut v = Viewport::new();
    v.set_px_per_bar(MAX_CANDLE_WIDTH);
    v.pan_pixels(500.0, 400);
    assert!(!v.follows_live());
    v.snap_to_live_overview(800.0);
    assert!(v.follows_live(), "the overview is the live edge");
    assert_eq!(v.px_per_bar(), 800.0 / OVERVIEW_BARS as f32);
    // A wide pane caps at the opening spacing, never wider.
    let mut wide = Viewport::new();
    wide.set_px_per_bar(MAX_CANDLE_WIDTH);
    wide.snap_to_live_overview(4_000.0);
    assert_eq!(wide.px_per_bar(), DEFAULT_PX_PER_BAR);
}

/// A new series keeps the pane's own opening spacing and drops the zoom and
/// the place the trader left the old one at.
#[test]
fn a_new_series_opens_on_the_panes_own_spacing() {
    let mut v = Viewport::new();
    v.open_at_px_per_bar(FLOW_OPENING_PX_PER_BAR);
    v.zoom(3.0);
    v.pan_pixels(300.0, 400);
    v.reopen();
    assert_eq!(v.px_per_bar(), FLOW_OPENING_PX_PER_BAR);
    assert!(v.follows_live());
    v.zoom(3.0);
    v.reset_zoom();
    assert_eq!(v.px_per_bar(), FLOW_OPENING_PX_PER_BAR);
}

/// Never a zoom-in: a trader already zoomed out keeps the wider view.
#[test]
fn the_live_overview_from_zoom_out_keeps_the_spacing() {
    let mut v = Viewport::new();
    v.set_px_per_bar(2.0);
    v.pan_pixels(300.0, 4_000);
    v.snap_to_live_overview(800.0);
    assert!(v.follows_live());
    assert_eq!(v.px_per_bar(), 2.0, "the overview never zooms in");
}

/// A narrow pane stops at the floor rather than squeezing to one pixel.
#[test]
fn the_live_overview_in_a_narrow_pane_stops_at_its_floor() {
    let mut v = Viewport::new();
    v.set_px_per_bar(64.0);
    v.snap_to_live_overview(200.0);
    assert_eq!(v.px_per_bar(), OVERVIEW_MIN_PX_PER_BAR);
    // No usable width: back to live, the zoom untouched.
    let mut blind = Viewport::new();
    blind.set_px_per_bar(64.0);
    blind.pan_pixels(640.0, 400);
    blind.snap_to_live_overview(0.0);
    assert!(blind.follows_live());
    assert_eq!(blind.px_per_bar(), 64.0);
    blind.snap_to_live_overview(f32::NAN);
    assert_eq!(blind.px_per_bar(), 64.0);
}

/// A second double click changes nothing.
#[test]
fn the_live_overview_is_idempotent() {
    for start in [MAX_CANDLE_WIDTH, 20.0, 6.0, MIN_PX_PER_BAR] {
        let mut v = Viewport::new();
        v.set_px_per_bar(start);
        assert_eq!(v.overview_px_per_bar(1_000.0), start.min(1_000.0 / 160.0));
        v.snap_to_live_overview(1_000.0);
        let once = (v.px_per_bar(), v.follows_live());
        v.snap_to_live_overview(1_000.0);
        assert_eq!((v.px_per_bar(), v.follows_live()), once, "from {start}");
    }
}

/// A candle is hit on its wick span and its slot, with the pick
/// tolerance around both; open canvas above it is not the candle.
#[test]
fn a_candle_is_hit_on_its_range_and_its_slot() {
    let mut v = Viewport::new();
    v.set_px_per_bar(40.0);
    let (right, total) = (1_000.0, 50);
    // Every candle spans y 300..340.
    let wick = |_slot: usize| Some((300.0, 340.0));
    let x = v.x_center(45, right, total);
    assert!(v.on_candle([x, 320.0], right, total, wick));
    assert!(v.on_candle(
        [x + 19.0, 300.0 - CANDLE_PICK_TOLERANCE_PX],
        right,
        total,
        wick
    ));
    assert!(!v.on_candle(
        [x, 300.0 - CANDLE_PICK_TOLERANCE_PX - 1.0],
        right,
        total,
        wick
    ));
    assert!(!v.on_candle([x, 100.0], right, total, wick), "open canvas");
    // Past the newest bar there is no candle at all.
    let future = v.x_center(49, right, total) + 2.0 * v.candle_width();
    assert!(!v.on_candle([future, 320.0], right, total, |_| Some((0.0, 700.0))));
    // A slot with no bar behind it is not a candle.
    assert!(!v.on_candle([x, 320.0], right, total, |_| None));
    assert!(!v.on_candle([x, 320.0], right, 0, wick));
}

/// At a narrow zoom the tolerance, not the one-pixel slot, sets the
/// reach: a near miss still lands on the neighbouring candle.
#[test]
fn a_narrow_candle_is_hit_within_the_pick_tolerance() {
    let mut v = Viewport::new();
    v.set_px_per_bar(MIN_PX_PER_BAR);
    let (right, total) = (1_000.0, 500);
    let x = v.x_center(400, right, total);
    let wick = |slot: usize| (slot == 400).then_some((300.0, 340.0));
    assert!(v.on_candle([x + CANDLE_PICK_TOLERANCE_PX, 320.0], right, total, wick));
    assert!(!v.on_candle(
        [x + CANDLE_PICK_TOLERANCE_PX + 1.5, 320.0],
        right,
        total,
        wick
    ));
}

/// The newest bar is in view while following and while pushed into empty
/// canvas, at any zoom; one bar into the past it is not.
#[test]
fn the_newest_bar_shows_until_the_view_is_held_in_the_past() {
    let mut v = Viewport::new();
    assert!(v.shows_newest(0) && v.shows_newest(50));
    v.pan_pixels(-3.0 * v.px_per_bar(), 50);
    assert!(!v.follows_live() && v.shows_newest(50), "pushed left");
    v.zoom(2.0);
    assert!(v.shows_newest(50), "zoomed");
    assert!(!v.shows_newest(60), "the market went past the held edge");
    v.snap_to_live();
    v.pan_pixels(2.0 * v.px_per_bar(), 50);
    assert!(!v.shows_newest(50), "into history");
}

/// Bars that open while the trader holds what is drawn stay out of the
/// window; let go, the edge comes back to the newest bar in small steps.
#[test]
fn the_live_edge_stands_still_under_a_hand_then_eases_back() {
    let mut view = Viewport::new();
    let held = view.right_edge_bar(100);
    for total in 101..=105 {
        assert!(!view.hold_live_edge(1, true, 0.016));
        assert_eq!(view.right_edge_bar(total), held, "{total} bars");
    }
    assert!(view.follows_live() && view.shows_newest(105));
    let mut before = held;
    let mut frames = 0;
    while view.hold_live_edge(0, false, 0.016) {
        let now = view.right_edge_bar(105);
        assert!(now > before && now - before < 0.5, "{before} to {now}");
        before = now;
        frames += 1;
    }
    assert_eq!(view.right_edge_bar(105), 104.0);
    assert!((20..=120).contains(&frames), "{frames} frames");
    // A pan takes the edge from where it stood, and holds it as any other.
    view.hold_live_edge(3, true, 0.016);
    view.pan_pixels(view.px_per_bar(), 108);
    assert_eq!(view.right_edge_bar(108), 103.0);
    assert!(!view.hold_live_edge(1, true, 0.016));
    assert_eq!(view.right_edge_bar(109), 103.0);
}
