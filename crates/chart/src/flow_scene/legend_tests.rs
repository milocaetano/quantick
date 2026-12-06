use quantick_appearance::FontRole;
use quantick_appearance::scene::{ScenePrim, TextMeasure, texts};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::config::painting::{
    LEGEND_BORDER_WIDTH_PX, LEGEND_OUTER_MARGIN_PX, MAX_LEGEND_TOP_INSET_FRAC,
};
use quantick_orderflow::config::theme::{LEGEND_HEADER_CLEARANCE_PX, OrderflowRenderStyle};

use super::legend::{LegendScene, compact_legend, legend_tick_regions};
use crate::flow_execution::{FlowDisc, FlowPresentation, FlowRegionRole, FlowRegionVisual};
use crate::flow_geometry::FlowRect;

/// Glyphs of a fixed advance, so placement does not depend on a font.
struct FixedFont;

impl TextMeasure for FixedFont {
    fn measure(&self, text: &str, _: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * size * 0.6, size * 1.2]
    }
}

fn area(width: f32, height: f32) -> FlowRect {
    FlowRect::from_corners((0.0, 0.0), (width, height))
}

fn key(
    style: &OrderflowRenderStyle,
    area: FlowRect,
    regions: Option<&[FlowRegionVisual]>,
) -> Option<LegendScene> {
    compact_legend(style, area, 1, regions, &FixedFont)
}

/// The top of the ink: the panel's outline, half its stroke outside the box.
fn painted_top(key: &LegendScene) -> f32 {
    let top = |prim: &ScenePrim| match prim {
        ScenePrim::RectStroke(rect, _, stroke) => Some(rect[1] - stroke.width / 2.0),
        _ => None,
    };
    key.prims
        .iter()
        .filter_map(top)
        .fold(f32::INFINITY, f32::min)
}

fn peak(center: [f32; 2]) -> [FlowRegionVisual; 1] {
    let disc = FlowDisc {
        center,
        radius: 24.0,
    };
    [FlowRegionVisual {
        dot_index: 0,
        source_disc: disc,
        disc,
        role: FlowRegionRole::Peak,
        unresolved_overlap: false,
    }]
}

/// The key starts below whatever already owns the canvas's top-left
/// corner. It used to clear a constant 22 px — the chart header alone —
/// and printed straight through the indicator chips stacked under it.
#[test]
fn the_legend_starts_below_the_corner_it_was_told_about() {
    let rect = area(800.0, 400.0);
    let top_of_key = |inset: f32| {
        let style = OrderflowRenderStyle {
            legend_top_inset: inset,
            ..OrderflowRenderStyle::default()
        };
        key(&style, rect, None).map_or(f32::INFINITY, |key| painted_top(&key))
    };

    let header_only = top_of_key(LEGEND_HEADER_CLEARANCE_PX);
    let with_two_chips = top_of_key(LEGEND_HEADER_CLEARANCE_PX + 60.0);
    assert!(
        header_only.is_finite() && with_two_chips.is_finite(),
        "the key's panel has to be measurable: {header_only} / {with_two_chips}"
    );
    assert!(
        with_two_chips - header_only >= 59.0,
        "a taller corner has to push the key down by the same amount: \
             {header_only} → {with_two_chips}"
    );
    // And a caller that measured nothing still clears the header.
    assert!(top_of_key(0.0) >= rect.top + LEGEND_HEADER_CLEARANCE_PX);

    // Past half the canvas the corner belongs to whatever is stacked
    // there. The key stands down instead of printing over it — chrome
    // yields, and nothing it names stops being drawn.
    assert!(
        !top_of_key(rect.height() * MAX_LEGEND_TOP_INSET_FRAC + 1.0).is_finite(),
        "the key must draw nothing when the corner is full"
    );
}

#[test]
fn tick_chrome_keeps_live_l2_wrapping_and_header_stacks_at_the_preferred_top() {
    for width in [240.0, 600.0] {
        for inset in [
            LEGEND_HEADER_CLEARANCE_PX,
            LEGEND_HEADER_CLEARANCE_PX + 60.0,
        ] {
            let area = area(width, 400.0);
            let style = OrderflowRenderStyle {
                legend_top_inset: inset,
                aggression_layer: false,
                lane_aggression_layer: false,
                ..OrderflowRenderStyle::default()
            };
            let regions = peak([width / 2.0, inset + 220.0]);
            let key = key(&style, area, Some(&regions)).expect("the live L2 key remains visible");
            let bounds = key.footprint;
            assert_eq!(
                bounds.top,
                inset + LEGEND_OUTER_MARGIN_PX - LEGEND_BORDER_WIDTH_PX / 2.0,
                "{width} px wide, inset {inset}"
            );
            assert_eq!(
                bounds.intersect(area),
                bounds,
                "the key stays on the canvas"
            );
            let corners = [[bounds.left, bounds.top], [bounds.right, bounds.bottom]];
            assert!(!regions[0].disc.visible(corners));
            assert_eq!(painted_top(&key), bounds.top, "the footprint is the ink's");
            let texts: Vec<_> = texts(&key.prims).collect();
            assert!(
                texts.iter().any(|text| text.contains("liquidity")),
                "{texts:?}"
            );
            assert!(!texts.iter().any(|text| text.contains("FLOW")), "{texts:?}");
        }
    }
}

#[test]
fn tick_chrome_omits_a_blocked_l2_key() {
    let style = OrderflowRenderStyle {
        aggression_layer: false,
        lane_aggression_layer: false,
        ..OrderflowRenderStyle::default()
    };
    let regions = peak([100.0, 40.0]);
    assert_eq!(key(&style, area(240.0, 80.0), Some(&regions)), None);
}

/// The tape alone wears no Buy/Sell key over its prints: its bubbles' colours are
/// the key, and nothing covers the high forming dot.
#[test]
fn the_tape_alone_wears_no_key() {
    let mut config = HeatmapConfig::default();
    config.live_lane.tape_only = true;
    config.live_lane.show_aggressions = true;
    config.live_lane.show_depth = false;
    let style = OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    let area = FlowRect::from_corners((30.0, 50.0), (311.0, 350.0));
    assert_eq!(key(&style, area, None), None, "no key on the tape");
}

#[test]
fn tick_regions_reach_the_legend_only_when_flow_replaces_a_tick_bubble_history() {
    let plan = FlowPresentation {
        regions: peak([40.0, 40.0]).to_vec(),
    };
    let rows = [
        (true, true, true, "FLOW over tick bubbles"),
        (true, false, false, "tick bubbles off"),
        (false, true, false, "FLOW beside the history"),
        (false, false, false, "neither"),
    ];
    for (replaces_history, tick_bubbles, reaches, row) in rows {
        let regions = legend_tick_regions(replaces_history, tick_bubbles, Some(&plan));
        assert_eq!(regions.is_some(), reaches, "{row}");
        if let Some(regions) = regions {
            assert_eq!(regions, plan.regions.as_slice(), "{row}");
        }
    }
}

/// Before the first regional plan is cached the key still knows it is on a
/// tick chart: it has nothing to keep clear of yet, which is not the same as
/// not being asked to.
#[test]
fn tick_regions_are_empty_not_absent_before_the_first_plan() {
    assert_eq!(legend_tick_regions(true, true, None), Some(&[][..]));
    assert_eq!(legend_tick_regions(false, true, None), None);
}
