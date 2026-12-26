use super::*;

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> FlowRect {
    FlowRect {
        left,
        top,
        right,
        bottom,
    }
}

/// The chip's click region is its paint: right-aligned inside the strip,
/// inset on every side, so the click can never miss the pixels.
#[test]
fn the_live_chip_sits_inside_the_strips_right_end() {
    let strip = rect(0.0, 576.0, 800.0, 600.0);
    assert_eq!(
        live_chip_rect(strip),
        rect(738.0, 579.0, 794.0, 597.0),
        "margin {LIVE_CHIP_MARGIN_PX}, width {LIVE_CHIP_WIDTH_PX}, inset {LIVE_CHIP_VPAD_PX}"
    );
}

/// With a jump-to-live chip up, the last price drops its progress, then itself, before
/// it takes the chip's room: a chip pushed over the divider would sit on the candles' own.
#[test]
fn the_last_price_leaves_a_live_chip_its_room_in_a_narrow_strip() {
    use crate::price_tag::RowChip;
    let row = rect(0.0, 576.0, 805.0, 598.0);
    let ink = quantick_appearance::PremultipliedRgba::from_rgb(1, 2, 3);
    let chip = |strip: Option<FlowRect>| {
        let texts = ("179725".to_owned(), Some("00:40".to_owned()));
        let row = past_live_chip(row, strip);
        RowChip::in_row(
            row,
            texts,
            [ink; 2],
            1.0,
            &quantick_appearance::scene::testkit::FixedMeasure,
        )
    };
    let free = chip(None).expect("a wide row holds it");
    let mut seen = Vec::new();
    for width in [400.0, 160.0, 130.0, 100.0] {
        let strip = row.right - width..row.right;
        let strip = rect(strip.start, row.top, strip.end, row.bottom);
        let shown = chip(Some(strip));
        let live = live_chip_rect(RowChip::beside(shown.as_ref(), strip));
        assert!(
            live.left >= strip.left,
            "{width}: {live:?} crosses the divider"
        );
        seen.push(shown.map_or(0.0, |chip| chip.bounds[2] - chip.bounds[0]));
    }
    let whole = free.bounds[2] - free.bounds[0];
    assert!((seen[0] - whole).abs() < 0.01, "{seen:?}");
    assert!(
        seen[3] == 0.0 && seen.is_sorted_by(|a, b| a >= b),
        "{seen:?}"
    );
}

/// The header is a strip carved off the pane, not an overlay: the selector
/// must never be painted across market data.
#[test]
fn the_pane_header_costs_the_chart_its_own_height() {
    let area = rect(0.0, 0.0, 400.0, 600.0);
    let bands = split_pane_header(area, 24.0);
    assert_eq!(bands.header, rect(0.0, 0.0, 400.0, 24.0));
    assert_eq!(
        bands.chart,
        rect(0.0, 24.0, 400.0, 600.0),
        "no gap, no overlap"
    );
    let short = split_pane_header(rect(0.0, 0.0, 400.0, 10.0), 24.0);
    assert_eq!(short.chart.height(), 0.0, "a short pane never inverts");
}
