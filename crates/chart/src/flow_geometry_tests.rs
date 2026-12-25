use super::*;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::TapeHorizontalGeometry;
use rust_decimal::Decimal;

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> FlowRect {
    FlowRect {
        left,
        top,
        right,
        bottom,
    }
}

/// The depth map is switched per pane by the region it may paint, not by
/// dropping cells: a resting level that has been there since before the
/// tape's window opened is one continuous band across the divider, and
/// hiding the map over the candles has to cut it there rather than lose it.
#[test]
fn the_depth_map_is_cut_at_the_divider_rather_than_dropped() {
    let viewport = Viewport::new();
    let chart = rect(0.0, 0.0, 1000.0, 400.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let divider = layout.lane_left_x().expect("a lane has a boundary");

    assert_eq!(layout.layer_clip(true, true), Some(layout.chart_rect));
    assert_eq!(layout.layer_clip(true, false), Some(layout.history_rect()));
    assert_eq!(layout.layer_clip(false, true), Some(layout.lane_rect()));
    assert_eq!(layout.layer_clip(false, false), None);
    // The two regions meet at the divider and neither reaches past it, so
    // a band crossing it is cut, never doubled or dropped.
    assert!(layout.layer_clip(true, false).unwrap().right <= divider);
    assert!(layout.layer_clip(false, true).unwrap().left >= divider);

    // A canvas with no tape has one pane, and it is the candles'. The
    // lane's switch cannot blank a chart that has no lane.
    let laneless = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 0.0);
    assert!(laneless.lane_left_x().is_none());
    assert_eq!(laneless.layer_clip(true, false), Some(chart));
    assert_eq!(laneless.layer_clip(true, true), Some(chart));
    assert_eq!(laneless.layer_clip(false, true), None);
}

/// The lane is a pane of its own: a fixed band on the right edge of the
/// chart, with the candles' pane ending exactly where it opens.
#[test]
fn the_lane_is_a_fixed_band_on_the_right_edge() {
    let viewport = Viewport::new(); // candle_width 8, following
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    // Four regions: three bar slots and the lane, 300 px wide.
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let boundary = layout.lane_left_x().expect("a lane has a boundary");
    assert!(
        (boundary - 700.0).abs() < 0.01,
        "the band is the last 300 px"
    );

    // Bars keep their candle width, and the last one ends at the divider.
    let bar_width = (layout.x(1.0 / 4.0) - layout.x(0.0)).abs();
    assert!((bar_width - viewport.candle_width()).abs() < 0.01);
    assert!(
        (layout.x(3.0 / 4.0) - boundary).abs() < 0.01,
        "the candles' pane ends exactly where the lane opens"
    );
    // ...and the lane spans the band, whatever the candles are worth.
    assert!((layout.x(1.0) - chart.right).abs() < 0.01);
    assert_eq!(layout.lane_rect(), rect(700.0, 0.0, 1000.0, 100.0));

    let no_lane = ProjectedLayout::new(chart, &viewport, 4, 0, 4, 0.0);
    assert_eq!(no_lane.lane_left_x(), None);
    let flat_width = (no_lane.x(1.0) - no_lane.x(3.0 / 4.0)).abs();
    assert!((flat_width - viewport.candle_width()).abs() < 0.01);
    assert!((no_lane.x(1.0) - chart.right).abs() < 0.01);
}

#[test]
fn the_lane_is_the_only_region_wider_than_a_candle() {
    let viewport = Viewport::new(); // candle_width 8, following
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    // 3 regions: 2 bar slots and the lane, 32 px wide — four candles' worth
    // at this zoom, and still 32 px at any other.
    let layout = ProjectedLayout::new(chart, &viewport, 2, 0, 3, 32.0);
    let closed_w = (layout.x(1.0 / 3.0) - layout.x(0.0)).abs();
    let live_w = (layout.x(1.0) - layout.x(2.0 / 3.0)).abs();
    assert!(closed_w > 0.0);
    assert!(
        (live_w - closed_w * 4.0).abs() < 0.01,
        "the lane should be 4x a bar slot: bar={closed_w} lane={live_w}"
    );
}

/// The divider sits on the chart's left edge when the tape takes the whole
/// width, and a lane wider than the chart is still no lane.
#[test]
fn a_whole_width_lane_puts_the_divider_on_the_left_edge() {
    let chart = rect(60.0, 0.0, 1060.0, 400.0);
    assert_eq!(lane_divider_x(chart, 1_000.0), Some(60.0));
    assert_eq!(lane_divider_x(chart, 1_000.5), None);
    assert_eq!(lane_divider_x(chart, 350.0), Some(710.0));
    assert_eq!(lane_divider_x(chart, f32::NAN), None);
    let viewport = Viewport::new();
    let tape = ProjectedLayout::new(chart, &viewport, 3, 0, 4, chart.width());
    assert_eq!(tape.lane_rect(), chart, "the tape fills the canvas");
}

/// The point of the pane: every chart movement leaves the tape alone.
#[test]
fn panning_and_zooming_the_candles_never_move_the_lane() {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let mut panned = Viewport::new();
    panned.pan_pixels(240.0, 60); // 30 candles into history
    let mut zoomed = Viewport::new();
    zoomed.zoom(4.0);

    let still = Viewport::new();
    let reference = ProjectedLayout::new(chart, &still, 60, 0, 5, 300.0);
    for viewport in [&panned, &zoomed] {
        let moved = ProjectedLayout::new(chart, viewport, 60, 0, 5, 300.0);
        assert_eq!(moved.lane_left_x(), reference.lane_left_x());
        // Same instant on the tape, same pixel — however the candles moved.
        for position in [0.85_f64, 0.9, 1.0] {
            assert!(
                (moved.x(position) - reference.x(position)).abs() < 0.01,
                "the tape moved with the candles at {position}"
            );
        }
    }
}

/// A bar panned off the right of its own pane scrolls out of sight instead
/// of being drawn over the tape.
#[test]
fn a_candle_panned_behind_the_tape_is_clipped_to_its_own_pane() {
    let mut viewport = Viewport::new();
    viewport.pan_pixels(80.0, 20); // 10 candles into history
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let layout = ProjectedLayout::new(chart, &viewport, 20, 0, 21, 300.0);
    let divider = layout.lane_left_x().expect("a lane has a boundary");

    // The newest bar is now right of the divider, and its pane stops there.
    let newest = 19.5 / 21.0;
    assert!(layout.x(newest) > divider);
    assert!(layout.pane(newest).right <= divider + 0.01);
    // A band entirely past the divider is clipped away to nothing...
    assert!(!layout.band(newest, newest, 0.1, 0.2, 1.0).is_positive());
    // ...while the tape's own pane starts there and reaches the edge.
    assert!((layout.pane(1.0).left - divider).abs() < 0.01);
    assert!((layout.pane(1.0).right - chart.right).abs() < 0.01);
}

/// A band crossing the divider is clipped by neither pane; one whose history
/// end has scrolled off the candles' pane keeps only the tape's part.
#[test]
fn a_band_across_the_divider_spans_both_panes_until_its_history_scrolls_off() {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let still = Viewport::new();
    let layout = ProjectedLayout::new(chart, &still, 60, 0, 5, 300.0);
    assert_eq!(layout.span_pane(0.5, 0.9), chart);
    assert_eq!(layout.span_pane(0.9, 1.0), layout.lane_rect());
    assert_eq!(layout.span_pane(0.1, 0.2), layout.history_rect());

    let mut panned = Viewport::new();
    panned.pan_pixels(80.0, 60); // the newest bars behind the tape
    let ahead = ProjectedLayout::new(chart, &panned, 60, 56, 5, 300.0);
    assert!(ahead.x(0.7) >= ahead.lane_left_x().unwrap());
    assert_eq!(ahead.span_pane(0.7, 0.9), ahead.lane_rect());
}

/// A band thinner than the readable minimum grows about its centre, and the
/// orientation flip turns it over with the chart.
#[test]
fn a_thin_band_grows_to_the_minimum_about_its_centre_and_flips_with_the_chart() {
    let viewport = Viewport::new();
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let band = layout.band(0.0, 0.25, 0.5, 0.51, 4.0);
    assert!((band.height() - 4.0).abs() < 1e-4, "{band:?}");
    assert!(((band.top + band.bottom) / 2.0 - 50.5).abs() < 1e-4);
    let flipped = layout.with_inverted(true).band(0.0, 0.25, 0.1, 0.2, 1.0);
    assert!((flipped.top - 80.0).abs() < 1e-4 && (flipped.bottom - 90.0).abs() < 1e-4);
    let inverted = layout.with_inverted(true);
    assert_eq!(inverted.x(0.5), layout.x(0.5), "time never turns over");
    assert!(layout.band(f64::NAN, 0.25, 0.1, 0.2, 1.0).is_finite());
}

#[test]
fn ordinary_lane_opening_never_stretches_old_depth_across_forward_space() {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    for native in [false, true] {
        for inverted in [false, true] {
            let mut layout =
                ProjectedLayout::new(chart, &viewport, 60, 56, 5, 300.0).with_inverted(inverted);
            if native {
                layout.tape_geometry = Some(TapeHorizontalGeometry::resolve(
                    300.0,
                    100.0,
                    &quantick_orderflow::BubbleStyle::default(),
                ));
            }
            let divider = layout.lane_left_x().unwrap();
            let band = layout.band(0.8, 0.9, 0.2, 0.3, 1.0);
            let opening = layout.with_lane_only().x(0.8);
            assert!((band.left - opening).abs() < 0.01);
            assert!(band.left >= divider);
            let preview = layout.current_book_preview_rect(0.2, 0.3);
            assert!(preview.is_positive());
            assert!((preview.right - divider).abs() < 0.01);
            assert!(preview.left < divider);
            assert!(preview.intersect(band).width() <= 0.01);
            assert_eq!(preview.top, layout.y(0.2).min(layout.y(0.3)));
        }
    }
}

/// A band that begins exactly at the tape's opening is the tape's at every
/// count of slots: `1 - 1/7` lies past `6/7`, and a band taken for a candle's
/// there was painted over the strip as well.
#[test]
fn a_band_from_the_tapes_opening_stays_on_the_tape_at_every_slot_count() {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 500);
    for slots in 2..=400_usize {
        let layout = ProjectedLayout::new(chart, &viewport, 500, 500 - slots, slots, 300.0);
        let divider = layout.lane_left_x().unwrap();
        let opening = (slots - 1) as f64 / slots as f64;
        let band = layout.band(opening, 1.0, 0.2, 0.3, 1.0);
        assert!(
            band.left >= divider - 0.01,
            "{slots} slots: the band starts at {}, left of the divider {divider}",
            band.left
        );
    }
}

/// A live strip on the candles' side of the divider: the candles' pane, and every
/// bar mapped into it, ends where the strip starts; the tape still opens on the
/// divider, as wide as it was.
#[test]
fn a_trail_strip_ends_the_candles_short_of_the_divider() {
    let chart = rect(0.0, 0.0, 1_000.0, 600.0);
    let viewport = Viewport::new();
    let plain = ProjectedLayout::new(chart, &viewport, 10, 0, 11, 300.0);
    let mut layout = plain;
    layout.trail_strip_px = 84.0;
    assert_eq!(plain.history_rect().right, 700.0);
    assert_eq!(layout.history_rect().right, 616.0);
    assert_eq!(layout.lane_rect(), plain.lane_rect());
    assert_eq!(layout.lane_left_x(), Some(700.0));
    let newest = |layout: ProjectedLayout<'_>| layout.x(9.5 / 11.0);
    assert!((newest(plain) - newest(layout) - 84.0).abs() < 1e-3);
}

/// The native tape's book spans the whole lane: a lead band from the lane's
/// left edge, a live current row to its right edge, a stale one only to NOW.
#[test]
fn the_tape_book_reaches_both_lane_edges() {
    let viewport = Viewport::new();
    let chart = rect(20.0, 30.0, 620.0, 430.0);
    let mut config = HeatmapConfig::default();
    config.volume_dots.enabled = true;
    config.live_lane.enabled = true;
    config.live_lane.tape_only = true;
    config.live_lane.depth_time_averaging = true;
    let mut style = OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    style.bubbles.max_radius = 48.0;
    let mut layout = ProjectedLayout::new(chart, &viewport, 1, 0, 2, chart.width());
    layout.tape_geometry =
        TapeHorizontalGeometry::from_style(&style, layout.lane_width_px, chart.height());
    let geometry = layout.tape_geometry.expect("an averaged native tape");
    assert!(geometry.inset_px > 0.0);
    let cell = |x0: f64, lead_span: Option<(f64, f64)>, current_book: bool| HeatmapCell {
        generation: 1,
        side: quantick_orderflow::RestingSide::Bid,
        price_bucket: Decimal::from(99),
        quantity: Decimal::from(5),
        x0,
        x1: if lead_span.is_some() { 0.5 } else { 1.0 },
        y0: 0.2,
        y1: 0.3,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: false,
        current_book,
        lead_span,
    };
    let lead = layout.heat_cell_rect(&cell(0.5, Some((-1.0, -0.05)), false), 1.0, true);
    assert!((lead.left - chart.left).abs() < 0.001, "{lead:?}");
    let older = chart.left + geometry.x(-0.05);
    assert!(older > chart.left && lead.right > lead.left);
    assert!((lead.right - older).abs() < 0.001, "on the dots' clock");
    let cut = layout.heat_cell_rect(&cell(0.5, Some((-1.0, -0.9)), false), 1.0, true);
    assert_eq!(
        cut,
        FlowRect::NOTHING,
        "a lead cut at the edge is no sliver"
    );
    let current = cell(0.75, None, true);
    let live = layout.heat_cell_rect(&current, 1.0, true);
    assert!((live.right - chart.right).abs() < 0.001, "{live:?}");
    assert!((live.left - (chart.left + geometry.x(0.5))).abs() < 0.001);
    let stale = layout.heat_cell_rect(&current, 1.0, false);
    assert!((stale.right - (chart.left + geometry.x(1.0))).abs() < 0.001);
    let observed = layout.heat_cell_rect(&cell(0.75, None, false), 1.0, true);
    assert_eq!(
        observed,
        layout.band(0.75, 1.0, 0.2, 0.3, 1.0),
        "the rest stays put"
    );
}

/// Off the tape a current-book row that only previews the book covers nothing;
/// a historical cell is its band.
#[test]
fn a_heat_cell_off_the_tape_is_its_band_and_a_bare_preview_row_is_nothing() {
    let viewport = Viewport::new();
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let mut cell = HeatmapCell {
        generation: 1,
        side: quantick_orderflow::RestingSide::Ask,
        price_bucket: Decimal::from(101),
        quantity: Decimal::from(2),
        x0: 0.1,
        x1: 0.4,
        y0: 0.6,
        y1: 0.7,
        intensity: 0.5,
        alpha: 0.5,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    };
    assert_eq!(
        layout.heat_cell_rect(&cell, 1.0, true),
        layout.band(0.1, 0.4, 0.6, 0.7, 1.0)
    );
    cell.current_book = true;
    cell.x1 = cell.x0;
    assert_eq!(layout.heat_cell_rect(&cell, 1.0, true), FlowRect::NOTHING);
}

/// A ten-slot chart whose first three are venue prefix, showing slots 2..10
/// on a 1000 x 400 canvas: a 300 px lane and candles ending 10 px short of it.
fn flow_window(edit: impl FnOnce(&mut FlowWindowInputs<'_>)) -> FlowWindow {
    let viewport = Viewport::new();
    let mut inputs = FlowWindowInputs {
        viewport: &viewport,
        total: 10,
        prefix_len: 3,
        start: 2,
        end: 10,
        closed_total: 9,
        chart: rect(0.0, 0.0, 1000.0, 400.0),
        history: rect(0.0, 0.0, 690.0, 400.0),
        lane_width_px: 300.0,
    };
    edit(&mut inputs);
    FlowWindow::new(inputs)
}

/// One print's bar, open and closed at `ms`: the engine's own fold.
fn bar_at(ms: i64) -> quantick_engine::Bar {
    quantick_engine::Bar::opened_by(&quantick_engine::Trade {
        agg_id: ms as u64,
        timestamp_ms: ms,
        price: Decimal::ONE_HUNDRED,
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    })
}

#[test]
fn flow_window_slots_are_state_relative_and_saturate_inside_the_venue_prefix() {
    let px_per_bar = Viewport::new().px_per_bar();
    let window = flow_window(|_| {});
    assert_eq!(window.slots, 0..7, "slot 2 is inside the 3-bar prefix");
    assert_eq!(window.pixels, (7.0 * px_per_bar, 400.0));

    let window = flow_window(|inputs| inputs.start = 5);
    assert_eq!(window.slots, 2..7, "past the prefix, slots shift by it");
}

#[test]
fn flow_window_clip_spans_the_history_width_back_from_the_right_edge() {
    let px_per_bar = Viewport::new().px_per_bar();
    let window = flow_window(|_| {});
    // The newest of ten slots is 9; its right edge, state-relative, is 10 - 3.
    let right = 7.0;
    assert_eq!(window.clip, (right - 690.0 / f64::from(px_per_bar), right));
}

#[test]
fn flow_window_trail_strip_is_the_gap_between_candles_and_divider() {
    assert_eq!(flow_window(|_| {}).trail_strip_px, 10.0);
    let flush = flow_window(|inputs| inputs.history = rect(0.0, 0.0, 700.0, 400.0));
    assert_eq!(flush.trail_strip_px, 0.0);
}

#[test]
fn flow_window_timeline_starts_at_the_first_state_bar_across_the_venue_seam() {
    assert_eq!(
        flow_window(|_| {}).first_state_slot,
        3,
        "a window straddling the seam starts its timeline at the seam",
    );
    let past_seam = flow_window(|inputs| {
        inputs.total = 100;
        inputs.closed_total = 99;
        (inputs.start, inputs.end) = (40, 60);
    });
    assert_eq!(
        past_seam.first_state_slot, 32,
        "the projected slice's first slot, past the seam"
    );
}

#[test]
fn overscan_widens_each_side_by_a_snapped_block_and_stops_at_the_newest_slot() {
    // (start, end, total, projected): blocks of a quarter of the slice,
    // rounded up to a power of two and never under four slots.
    let rows = [
        ((40, 60, 100), (32, 72), "a 20-slot slice: blocks of 8"),
        ((41, 59, 100), (36, 64), "an 18-slot slice: blocks of 4"),
        ((0, 10, 10), (0, 10), "the whole series: nothing to widen"),
        (
            (90, 100, 100),
            (84, 100),
            "at the newest slot: the left side only",
        ),
        ((300, 500, 1000), (192, 576), "200 slots: blocks of 64"),
        (
            (5, 5, 10),
            (0, 10),
            "an empty slice still gets a block a side",
        ),
    ];
    for ((start, end, total), projected, why) in rows {
        assert_eq!(overscan(start, end, total), projected, "{why}");
    }
}

/// A zoom out or a pan smaller than a block keeps every visible slot inside
/// the slice already projected, whatever the request it now sends.
#[test]
fn overscan_holds_the_visible_slice_across_a_block_of_movement() {
    let (start, end, total) = (400, 600, 1000);
    let (low, high) = overscan(start, end, total);
    for moved in [(337, 600), (350, 550), (420, 630), (336, 663)] {
        assert!(
            low <= moved.0 && moved.1 <= high,
            "{moved:?} inside {low}..{high}"
        );
    }
}

#[test]
fn flow_window_marks_the_lane_and_the_newest_bar() {
    let window = flow_window(|_| {});
    assert!(window.lane && window.on_newest_bar);

    let laneless = flow_window(|inputs| inputs.lane_width_px = 0.0);
    assert!(!laneless.lane, "no lane drawn, none projected");
    let panned = flow_window(|inputs| {
        inputs.total = 100;
        (inputs.start, inputs.end) = (40, 60);
    });
    assert!(!panned.on_newest_bar, "a slice short of the newest bar");
    let near = flow_window(|inputs| {
        inputs.total = 100;
        (inputs.start, inputs.end) = (78, 98);
    });
    assert!(near.on_newest_bar, "its overscan reaches the newest bar");
}

#[test]
fn flow_window_pane_geometry_carries_the_lane_bars_of_its_window() {
    let px_per_bar = Viewport::new().px_per_bar();
    let closed = [bar_at(1_000), bar_at(5_000), bar_at(9_000)];
    let partial = bar_at(9_500);
    let geometry = flow_window(|_| {}).pane_geometry(&closed, Some(&partial), 1_000);
    assert_eq!(geometry.px_per_bar, px_per_bar);
    assert_eq!(geometry.lane_width_px, 300.0);
    assert_eq!(geometry.lane_window_ms, 1_000);
    assert_eq!(geometry.height_px, 400.0);
    assert_eq!(
        geometry.lane_bars,
        lane_bars(&closed, Some(&partial), 1_000),
        "the series' bars the tape may reach over the window",
    );
}

/// A row the worker placed on prices `100..200` paints, after the axis moved
/// to `150..250`, at its price on the axis painted now: a bubble's place.
#[test]
fn a_stale_heat_row_paints_at_its_price_on_the_current_axis() {
    let viewport = Viewport::new();
    let mut projection = quantick_orderflow::HeatmapProjection::empty(
        true,
        quantick_orderflow::EffectiveGrouping::resolve(
            quantick_orderflow::DisplayGrouping::Native,
            Decimal::ONE,
            Decimal::ONE,
        ),
    );
    projection.price_window =
        quantick_orderflow::projection::PriceWindow::new(Decimal::from(100), Decimal::from(200));
    let shift = MarketTransform::IDENTITY.onto_axis(&projection, (150.0, 250.0));
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1000.0, 100.0), &viewport, 3, 0, 4, 300.0)
        .with_transform(shift);
    // Prices 160..150 were rows 0.4..0.5; on 150..250 they are 0.9..1.0.
    let row = layout.band(0.1, 0.4, 0.4, 0.5, 1.0);
    assert!(
        (row.top - 90.0).abs() < 1e-3 && (row.bottom - 100.0).abs() < 1e-3,
        "{row:?}"
    );
}

/// One band of the held-book fixture: its span as fractions of the read,
/// its rows' prices and, unique to it, its quantity.
type HeldBand = ((f64, f64), (i64, i64), i64);

const HELD_BANDS: [HeldBand; 6] = [
    ((0.0, 0.12), (120, 130), 1),
    ((0.05, 0.55), (140, 150), 2),
    ((0.3, 0.9), (160, 170), 3),
    ((0.6, 1.0), (100, 110), 4),
    ((0.93, 1.0), (180, 190), 5),
    ((0.0, 1.0), (150, 160), 6),
];

/// The fixture book over `[0, 60 s)`, one sequence gap in it, with `lead_ms` read each side, its
/// rows on `prices`.
fn held_book(
    prices: quantick_orderflow::projection::PriceWindow,
    lead_ms: i64,
) -> quantick_orderflow::projection::PastHeat {
    let grouping = quantick_orderflow::EffectiveGrouping::resolve(
        quantick_orderflow::DisplayGrouping::Native,
        Decimal::ONE,
        Decimal::ONE,
    );
    let mut heat = quantick_orderflow::projection::PastHeat::empty(0, 60_000, prices, grouping);
    heat.lead_ms = lead_ms;
    heat.lead_capped = lead_ms > 0;
    let y = |price: i64| {
        prices
            .y_unclamped(Decimal::from(price))
            .expect("a finite row")
    };
    heat.cells = HELD_BANDS
        .iter()
        .map(|&((x0, x1), (low, high), quantity)| HeatmapCell {
            generation: 1,
            side: quantick_orderflow::RestingSide::Bid,
            price_bucket: Decimal::from(low),
            quantity: Decimal::from(quantity),
            x0,
            x1,
            y0: y(high),
            y1: y(low),
            intensity: 0.5,
            alpha: 1.0,
            carried: false,
            time_averaged: false,
            current_book: false,
            lead_span: None,
        })
        .collect();
    heat.gaps = vec![quantick_orderflow::GapPrimitive {
        from_generation: Some(1),
        to_generation: Some(2),
        x0: 0.2,
        x1: 0.25,
        reason: "sequence_gap".to_owned(),
        lead_span: None,
    }];
    heat
}

/// Each band's painted rect, by quantity: the pieces a band is cut into
/// joined into the one rect they cover; none for a band off the axis.
fn held_rects(
    projection: &quantick_orderflow::HeatmapProjection,
    layout: ProjectedLayout<'_>,
    style: &OrderflowRenderStyle,
) -> std::collections::BTreeMap<i64, FlowRect> {
    let layout = crate::flow_scene::context::RenderContext::new(projection, layout, style).layout;
    let mut rects = std::collections::BTreeMap::new();
    for cell in projection.cells.iter() {
        let piece = layout.heat_cell_rect(cell, 0.0, false);
        // A band off the axis paints nothing: the outright placement clamps
        // it to a sliver at the edge, the shifted one past it.
        if piece.right <= piece.left || piece.bottom - piece.top < 1.0 {
            continue;
        }
        let quantity = i64::try_from(cell.quantity.mantissa()).expect("a whole quantity");
        rects
            .entry(quantity)
            .and_modify(|joined: &mut FlowRect| {
                *joined = rect(
                    joined.left.min(piece.left),
                    joined.top.min(piece.top),
                    joined.right.max(piece.right),
                    joined.bottom.max(piece.bottom),
                );
            })
            .or_insert(piece);
    }
    rects
}

/// The fill rects `projection`'s gaps paint, its bands left out.
fn held_gap_fills(
    projection: &quantick_orderflow::HeatmapProjection,
    layout: ProjectedLayout<'_>,
    style: &OrderflowRenderStyle,
) -> Vec<[f32; 4]> {
    let gaps_only = quantick_orderflow::HeatmapProjection {
        cells: std::sync::Arc::new(Vec::new()),
        ..projection.clone()
    };
    let context = crate::flow_scene::context::RenderContext::new(&gaps_only, layout, style);
    crate::flow_scene::heatmap::heatmap_background(context.heat_frame(), None).map_or_else(
        Vec::new,
        |layer| {
            layer
                .prims
                .iter()
                .filter_map(|prim| match prim {
                    quantick_appearance::scene::ScenePrim::Rect(corners, ..) => Some(*corners),
                    _ => None,
                })
                .collect()
        },
    )
}

/// A held book placed once and moved at paint lands where one placed on
/// each clock and read on each axis does: pan steps from before its read
/// to past it, the axis moving down with them, every band and gap fill
/// within 1e-3 px, on a tape with insets and on one without.
#[test]
fn a_held_book_moved_at_paint_lands_where_one_placed_on_the_clock_does() {
    use quantick_orderflow::projection::{PastHeat, PlacedPastHeat, PriceWindow};
    use std::sync::Arc;
    let viewport = Viewport::new();
    let chart = rect(0.0, 0.0, 1000.0, 400.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let window = |low: i64, high: i64| {
        PriceWindow::new(Decimal::from(low), Decimal::from(high)).expect("a window")
    };
    for (averaging, lead_ms) in [(true, 10_000), (false, 0)] {
        let mut config = HeatmapConfig::default();
        config.volume_dots.enabled = true;
        config.live_lane.enabled = true;
        config.live_lane.tape_only = true;
        config.live_lane.depth_time_averaging = averaging;
        config.enabled = true;
        config.live_lane.show_depth = true;
        let style = OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
        let read = Arc::new(held_book(window(50, 250), lead_ms));
        let grouping = read.effective_grouping;
        let mut placed = PlacedPastHeat::default();
        let mut gaps_seen = 0;
        for step in 0..12_i64 {
            let (end_ms, window_ms) = (12_000 + step * 5_000, 20_000);
            let axis = (100 - step * 5, 200 - step * 5);
            let clock = (end_ms, window_ms, 4);
            let held = placed.place(Some(&read), clock, grouping);
            let painted = layout.on_held(&held, Some((axis.0 as f64, axis.1 as f64)));
            let moved = held_rects(&held.projection, painted, &style);
            let on_axis: PastHeat = held_book(window(axis.0, axis.1), lead_ms);
            let outright = on_axis.placed(end_ms, window_ms, 4);
            let expected = held_rects(&outright, layout.with_lane_only(), &style);
            let row = format!("averaging {averaging}, step {step}");
            let gaps = held_gap_fills(&held.projection, painted, &style);
            let want = held_gap_fills(&outright, layout.with_lane_only(), &style);
            assert_eq!(gaps.len(), want.len(), "{row}: the same gaps show");
            for (got, want) in gaps.iter().zip(&want) {
                assert!(
                    got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
                    "{row}: gap at {got:?}, placed outright at {want:?}"
                );
            }
            gaps_seen += gaps.len();
            assert_eq!(
                moved.keys().collect::<Vec<_>>(),
                expected.keys().collect::<Vec<_>>(),
                "{row}: the same bands show"
            );
            for (quantity, want) in &expected {
                let got = moved[quantity];
                let off = [
                    got.left - want.left,
                    got.top - want.top,
                    got.right - want.right,
                    got.bottom - want.bottom,
                ];
                assert!(
                    off.iter().all(|px| px.abs() < 1e-3),
                    "{row}: band {quantity} at {got:?}, placed outright at {want:?}"
                );
            }
        }
        assert!(
            gaps_seen > 0,
            "averaging {averaging}: the pan crossed the gap"
        );
        assert_eq!(
            placed.placed_cells(),
            HELD_BANDS.len() as u64,
            "averaging {averaging}: the drag placed no band"
        );
    }
}

/// On a long history the slots in a rect cut on slot edges are its own,
/// however far the frame stands from the series' first bar.
#[test]
fn slots_within_a_rect_are_its_own_on_a_long_history() {
    for (total, px_per_bar) in [
        (120, 10.0),
        (20_000, 13.37),
        (100_000, 7.3),
        (100_000, 23.1),
    ] {
        let mut viewport = Viewport::new();
        viewport.set_px_per_bar(px_per_bar);
        // The frame stands off screen, as a fast drag leaves it.
        let first: usize = (total - 10_000.min(total / 2)).min(total - 60);
        let layout = ProjectedLayout::new(
            rect(0.0, 0.0, 400.0, 200.0),
            &viewport,
            total,
            first,
            60,
            0.0,
        );
        let (from, to) = (total - 20, total - 12);
        let band = rect(layout.slot_edge_x(from), 0.0, layout.slot_edge_x(to), 200.0);
        assert_eq!(
            layout.slots_within(0..total, band),
            from..to,
            "{total} bars at {px_per_bar} px"
        );
    }
}
