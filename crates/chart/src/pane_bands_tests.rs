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

/// The layout strip opens over the chart, so it costs the pane no height: the
/// body is 28 px taller than when a footer was carved from it.
#[test]
fn the_layout_strip_costs_a_pane_no_height() {
    let band = rect(20.0, 10.0, 420.0, 610.0);
    let bands = split_pane_layout_strip(band);
    assert_eq!(bands.body, band);
    assert_eq!(bands.layout_strip, rect(20.0, 610.0, 420.0, 610.0));
}
