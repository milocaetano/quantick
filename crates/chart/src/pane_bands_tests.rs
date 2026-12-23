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

/// A layout selector belongs to one pane, so its footer is carved from that
/// pane rather than overlaid on market data or reserved once globally.
#[test]
fn the_layout_strip_costs_each_pane_its_own_footer() {
    let bands = split_pane_layout_strip(rect(20.0, 10.0, 420.0, 610.0), 28.0);
    assert_eq!(bands.body, rect(20.0, 10.0, 420.0, 582.0), "no overlap");
    assert_eq!(bands.layout_strip, rect(20.0, 582.0, 420.0, 610.0));

    let tiny = split_pane_layout_strip(rect(0.0, 0.0, 100.0, 10.0), 28.0);
    assert_eq!(tiny.body.height(), 0.0, "a tiny band never inverts");
    assert_eq!(tiny.layout_strip.height(), 10.0, "the footer stays bounded");
}

/// The corner cell ends at the pane's own bottom-right corner, and a pane too
/// small for it keeps it inside.
#[test]
fn the_corner_cell_is_the_panes_bottom_right_corner() {
    let cases = [
        (
            "roomy",
            rect(10.0, 20.0, 810.0, 620.0),
            rect(746.0, 598.0, 810.0, 620.0),
        ),
        (
            "too small",
            rect(10.0, 20.0, 50.0, 30.0),
            rect(10.0, 20.0, 50.0, 30.0),
        ),
    ];
    for (name, pane, cell) in cases {
        assert_eq!(corner_cell(pane, 64.0, 22.0), cell, "{name}");
    }
}
