//! Golden tests for chart pane chrome and structural marks.

use quantick_appearance::color::PremultipliedRgba;
use quantick_engine::civil::CivilDate;
use quantick_orderflow::LaneView;

use super::{
    band_hint_prim, canvas_background_prims, day_rule_prims, empty_view_prim, flow_divider_prims,
    live_chip_prims, side_row_fill_prim,
};
use crate::day_turn::DayTurn;
use crate::flow_geometry::FlowRect;
use crate::viewport::Viewport;
use quantick_appearance::scene::testkit::assert_golden;

const RECT: FlowRect = FlowRect {
    left: 10.0,
    top: 20.0,
    right: 210.0,
    bottom: 120.0,
};

#[test]
fn day_rule_places_vertical_segments_at_visible_day_turns() {
    let viewport = Viewport::default();
    let candle_width = viewport.candle_width();
    let history = FlowRect {
        left: 0.0,
        top: 10.0,
        right: 200.0,
        bottom: 110.0,
    };
    let turns = [DayTurn {
        slot: 5,
        date: CivilDate::from_ymd(2026, 10, 8),
    }];
    let prims = day_rule_prims(&turns, &viewport, history, 10, candle_width);
    let x = viewport.x_center(5, history.right, 10) - candle_width / 2.0;
    assert_golden(&prims, &[&format!("segment {x},10 {x},110 w1 DayRule*1")]);
}

#[test]
fn canvas_background_splits_light_flow_and_dark_flow_surfaces() {
    let area = FlowRect {
        left: 0.0,
        top: 0.0,
        right: 300.0,
        bottom: 200.0,
    };
    let gutter = FlowRect {
        left: 250.0,
        top: 0.0,
        right: 300.0,
        bottom: 180.0,
    };
    let strip = FlowRect {
        left: 0.0,
        top: 180.0,
        right: 250.0,
        bottom: 200.0,
    };
    let bg = PremultipliedRgba::from_rgb(0x10, 0x12, 0x14);

    // Light flow: ChartCanvas outer + canvas_background plot island.
    assert_golden(
        &canvas_background_prims(area, Some((gutter, strip)), bg, true, true, false),
        &[
            "rect 0,0 300,200 r0 ChartCanvas*1",
            "rect 0,0 250,180 r0 #101214ff",
        ],
    );

    // Dark flow with layout: canvas_background outer + FlowSurface time strip.
    assert_golden(
        &canvas_background_prims(area, Some((gutter, strip)), bg, true, true, true),
        &[
            "rect 0,0 300,200 r0 #101214ff",
            "rect 0,180 300,200 r0 FlowSurface*1",
        ],
    );

    // Time pane (no orderflow): single canvas_background fill.
    assert_golden(
        &canvas_background_prims(area, Some((gutter, strip)), bg, false, true, true),
        &["rect 0,0 300,200 r0 #101214ff"],
    );
}

#[test]
fn band_hint_draws_half_pixel_inset_accent_rule() {
    assert_golden(
        &[band_hint_prim(10.0, 210.0, 40.0)],
        &["segment 10,40.5 210,40.5 w1 Accent*1"],
    );
}

#[test]
fn empty_view_centres_muted_notice() {
    assert_golden(
        &[empty_view_prim(RECT)],
        &[
            "text \"no bars in view — double-click to return to the live edge\" 110,70 Centre ChartLabel@16 TextMuted*1",
        ],
    );
}

#[test]
fn live_chip_is_a_quiet_plate_lit_under_the_pointer() {
    let chip = FlowRect {
        left: 100.0,
        top: 200.0,
        right: 150.0,
        bottom: 220.0,
    };
    for (hovered, fill, ink) in [
        (false, "TagBg", "CrosshairInk"),
        (true, "Accent", "ChipInk"),
    ] {
        assert_golden(
            &live_chip_prims(chip, hovered),
            &[
                &format!("rect 100,200 150,220 r2 {fill}*1"),
                &format!("text \"» live\" 125,210 Centre ChartLabel@11 {ink}*1"),
            ],
        );
    }
}

#[test]
fn side_row_fill_uses_canvas_token() {
    assert_golden(
        &[side_row_fill_prim(RECT)],
        &["rect 10,20 210,120 r0 Canvas*1"],
    );
}

#[test]
fn flow_divider_paints_one_line_in_its_own_ink_and_optional_indicator_trace() {
    let prims = flow_divider_prims(
        Some(LaneView::Beside),
        (0.0, 400.0),
        Some(240.0),
        30.0,
        230.0,
        Some(350.0),
    );
    assert_golden(
        &prims,
        &[
            "rect 239,30 241,230 r0 FlowDivider*1",
            "segment 240,230 240,350 w1 FlowDivider*0.5",
        ],
    );

    // Closed tape leaves no open divider.
    assert!(
        flow_divider_prims(
            Some(LaneView::CandlesOnly),
            (0.0, 400.0),
            Some(240.0),
            30.0,
            230.0,
            None,
        )
        .is_empty()
    );
}
