//! The canvas's compact key: which layers can draw right now, one glyph and
//! one label each, flowed into the corner the chart header leaves free.
//!
//! Chrome, not data: everything it names keeps drawing while it is hidden,
//! and it stands down rather than print over a stack of indicator chips.

use quantick_appearance::color::{RgbaExt, TRANSPARENT, rgba_unmultiplied};
use quantick_appearance::scene::{Align, Ink, Mesh, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba};
use quantick_orderflow::config::BubbleColors;
use quantick_orderflow::config::legend::{LegendGlyph, legend_entries};
use quantick_orderflow::config::painting::{
    LEGEND_BAND_WIDTH_PX, LEGEND_BORDER_WIDTH_PX, LEGEND_CORNER_RADIUS_PX, LEGEND_DOT_WIDTH_PX,
    LEGEND_ENTRY_GAP_PX, LEGEND_ENTRY_HEIGHT_PX, LEGEND_ENTRY_PADDING_PX, LEGEND_FONT_PX,
    LEGEND_GLYPH_GAP_PX, LEGEND_HEAT_HEIGHT_PX, LEGEND_HEAT_WIDTH_PX, LEGEND_INNER_MARGIN_PX,
    LEGEND_MIN_CHART_WIDTH_PX, LEGEND_MIN_CONTENT_WIDTH_PX, LEGEND_MIN_PANEL_WIDTH_PX,
    LEGEND_OUTER_MARGIN_PX, LEGEND_ROW_HEIGHT_PX, MAX_LEGEND_TOP_INSET_FRAC,
};
use quantick_orderflow::config::theme::{OrderflowRenderStyle, finite_unit};

use crate::flow_execution::{
    FLOW_CHROME_MAX_WIDTH_PX, FlowRegionVisual, flow_chrome_layout, place_flow_chrome,
};
use crate::flow_geometry::FlowRect;

type Palette = quantick_orderflow::config::theme::Palette<PremultipliedRgba>;

/// The key as painted, back to front, and the box it covers: its border and
/// every label, before any clip.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendScene {
    pub prims: Vec<ScenePrim>,
    pub footprint: FlowRect,
}

/// The canvas key over `chart_rect`, moved clear of the tick chart's
/// `tick_regions` where there are any; `None` where it stands down. The tape
/// alone wears none: its bubbles' colours are the only Buy/Sell key it needs.
#[must_use]
pub fn compact_legend(
    style: &OrderflowRenderStyle,
    chart_rect: FlowRect,
    grouping_multiple: u32,
    tick_regions: Option<&[FlowRegionVisual]>,
    measure: &dyn TextMeasure,
) -> Option<LegendScene> {
    let style = style.sanitized();
    let tape_alone = style.live_lane.tape_only && style.live_lane.enabled;
    if tape_alone || !style.show_legend || chart_rect.width() < LEGEND_MIN_CHART_WIDTH_PX {
        return None;
    }
    // The corner may already be full — a tall stack of indicator chips over a
    // short canvas. The key stands down rather than printing over them: it is
    // chrome, everything it names keeps drawing, and it comes back the moment
    // there is room (or a chip goes away).
    if style.legend_top_inset > chart_rect.height() * MAX_LEGEND_TOP_INSET_FRAC {
        return None;
    }
    // The legend is a key for what is on screen, so the aggression swatches
    // follow the bubble panel's colour overrides.
    let mut palette = style.colors(PremultipliedRgba::from_premultiplied);
    let opaque = |[r, g, b]: [u8; 3]| PremultipliedRgba::from_rgb(r, g, b);
    let colors = BubbleColors::resolve(&palette, &style.bubbles, opaque, |c| [c.r(), c.g(), c.b()]);
    palette.buy = colors.buy;
    palette.sell = colors.sell;
    let liquidity_label = if grouping_multiple > 1 {
        format!("liquidity · {grouping_multiple}×")
    } else {
        "liquidity".to_owned()
    };
    let entries = legend_entries(&style, liquidity_label);
    if entries.is_empty() {
        return None;
    }
    let sizes: Vec<[f32; 2]> = entries
        .iter()
        .map(|(_, label)| measure.measure(label, FontRole::ChartLabel, LEGEND_FONT_PX))
        .collect();
    let entry_height = sizes
        .iter()
        .map(|size| size[1])
        .fold(LEGEND_ENTRY_HEIGHT_PX, f32::max);
    let row_height = LEGEND_ROW_HEIGHT_PX.max(entry_height);
    let widths: Vec<f32> = entries
        .iter()
        .zip(&sizes)
        .map(|((glyph, _), size)| {
            glyph_width(*glyph) + LEGEND_GLYPH_GAP_PX + size[0] + LEGEND_ENTRY_PADDING_PX
        })
        .collect();

    let max_panel_width = style
        .legend_max_width
        .min((chart_rect.width() - LEGEND_OUTER_MARGIN_PX * 2.0).max(LEGEND_MIN_PANEL_WIDTH_PX));
    let max_panel_width = tick_regions.map_or(max_panel_width, |_| {
        max_panel_width.min(FLOW_CHROME_MAX_WIDTH_PX)
    });
    let inner_margin = LEGEND_INNER_MARGIN_PX;
    let max_content_width = (max_panel_width - inner_margin * 2.0).max(LEGEND_MIN_CONTENT_WIDTH_PX);
    let flow = flow_chrome_layout(&widths, max_content_width, row_height, LEGEND_ENTRY_GAP_PX);
    let size = [
        (flow.size[0] + inner_margin * 2.0).min(max_panel_width),
        flow.size[1] + inner_margin * 2.0,
    ];
    // The chart header owns the first text row at the top-left, and the pane
    // may have stacked indicator chips under it. Keep the legend below all of
    // it, so symbol/bar metadata and every chip remain readable at every
    // width — nothing at this corner prints over anything else.
    let corner = LEGEND_OUTER_MARGIN_PX;
    let min = [
        chart_rect.left + corner,
        chart_rect.top + (corner + style.legend_top_inset),
    ];
    let mut panel = [min, [min[0] + size[0], min[1] + size[1]]];
    let mut rect = [min[0], min[1], size[0], size[1]];
    if let Some(regions) = tick_regions {
        let area = [
            [chart_rect.left, chart_rect.top],
            [chart_rect.right, chart_rect.bottom],
        ];
        panel = place_flow_chrome(area, panel, regions)?;
        let [[left, top], [right, bottom]] = panel;
        rect = [left, top, right - left, bottom - top];
    }
    let mut prims = vec![
        ScenePrim::Rect(
            rect,
            LEGEND_CORNER_RADIUS_PX,
            palette.legend_background.into(),
        ),
        ScenePrim::RectStroke(
            rect,
            LEGEND_CORNER_RADIUS_PX,
            stroke(LEGEND_BORDER_WIDTH_PX, palette.legend_border),
        ),
    ];

    let half_border = LEGEND_BORDER_WIDTH_PX / 2.0;
    let [[left, top], [right, bottom]] = panel;
    let mut footprint = FlowRect {
        left: left - half_border,
        top: top - half_border,
        right: right + half_border,
        bottom: bottom + half_border,
    };
    let origin = [left + inner_margin, top + inner_margin];
    for (((glyph, label), size), offset) in entries.iter().zip(&sizes).zip(flow.positions) {
        let item = [origin[0] + offset[0], origin[1] + offset[1]];
        glyph_prims(&mut prims, *glyph, item, &palette, &style);
        let at = [
            item[0] + glyph_width(*glyph) + LEGEND_GLYPH_GAP_PX,
            item[1] + (entry_height - size[1]) / 2.0,
        ];
        footprint = FlowRect {
            left: footprint.left.min(at[0]),
            top: footprint.top.min(at[1]),
            right: footprint.right.max(at[0] + size[0]),
            bottom: footprint.bottom.max(at[1] + size[1]),
        };
        prims.push(ScenePrim::Text(TextRun {
            at,
            text: label.clone(),
            ink: palette.legend_text.into(),
            align: Align::TopLeft,
            font: FontRole::ChartLabel,
            size: LEGEND_FONT_PX,
        }));
    }
    Some(LegendScene { prims, footprint })
}

/// A key's glyph width, in pixels.
const fn glyph_width(glyph: LegendGlyph) -> f32 {
    match glyph {
        LegendGlyph::Heat => LEGEND_HEAT_WIDTH_PX,
        LegendGlyph::Buy | LegendGlyph::Sell => LEGEND_DOT_WIDTH_PX,
        LegendGlyph::Aligned | LegendGlyph::DepthOnly | LegendGlyph::Gap => LEGEND_BAND_WIDTH_PX,
    }
}

fn glyph_prims(
    prims: &mut Vec<ScenePrim>,
    glyph: LegendGlyph,
    origin: [f32; 2],
    palette: &Palette,
    style: &OrderflowRenderStyle,
) {
    let center = [
        origin[0] + glyph_width(glyph) / 2.0,
        origin[1] + LEGEND_ENTRY_HEIGHT_PX / 2.0,
    ];
    match glyph {
        LegendGlyph::Heat => {
            let [left, top, right, bottom] =
                around(center, [LEGEND_HEAT_WIDTH_PX, LEGEND_HEAT_HEIGHT_PX]);
            let mut mesh = Mesh::default();
            for index in 0..12 {
                let t0 = index as f32 / 12.0;
                let t1 = (index + 1) as f32 / 12.0;
                mesh.gradient_rect(
                    [lerp(left, right, t0), top, lerp(left, right, t1), bottom],
                    rgba(style.thermal_rgb(t0), 1.0),
                    rgba(style.thermal_rgb(t1), 1.0),
                );
            }
            prims.push(ScenePrim::Mesh(mesh));
        }
        LegendGlyph::Buy | LegendGlyph::Sell => {
            let side = if matches!(glyph, LegendGlyph::Buy) {
                palette.buy
            } else {
                palette.sell
            };
            prims.push(ScenePrim::Circle(
                center,
                5.0,
                side.gamma_multiply(0.82).into(),
            ));
            prims.push(ScenePrim::Ring(center, 5.0, stroke(0.8, side)));
        }
        LegendGlyph::Aligned => {
            let [left, top, right, bottom] = around(center, [LEGEND_BAND_WIDTH_PX, 6.0]);
            let wall = rgba(style.thermal_rgb(0.72), 0.92);
            let consumed = palette.consumption.gamma_multiply(0.22);
            let mut mesh = Mesh::default();
            // Resting wall on the left, consumed (fading) on the right.
            mesh.gradient_rect([left, top, center[0], bottom], wall, wall);
            mesh.gradient_rect([center[0], top, right, bottom], consumed, TRANSPARENT);
            prims.push(ScenePrim::Mesh(mesh));
            let front = [[center[0], top - 1.5], [center[0], bottom + 1.5]];
            prims.push(ScenePrim::Segment(front, stroke(1.4, palette.consumption)));
        }
        LegendGlyph::DepthOnly => {
            let [left, top, right, bottom] = around(center, [LEGEND_BAND_WIDTH_PX, 7.0]);
            let mut mesh = Mesh::default();
            let fill = palette.depth_only.gamma_multiply(0.4);
            mesh.gradient_rect([left, top, right, bottom], fill, TRANSPARENT);
            prims.push(ScenePrim::Mesh(mesh));
            let edge = [[left, top], [left, bottom]];
            prims.push(ScenePrim::Segment(edge, stroke(1.3, palette.depth_only)));
        }
        LegendGlyph::Gap => {
            let [left, top, right, bottom] = around(center, [LEGEND_BAND_WIDTH_PX, 8.0]);
            let rect = [left, top, right - left, bottom - top];
            prims.push(ScenePrim::Rect(rect, 0.0, palette.gap_fill.into()));
            for x in [left, right] {
                dashed_vertical(prims, x, [top, bottom], palette.gap_boundary);
            }
        }
    }
}

/// A gap's boundary: 2 px dashes 1.5 px apart down `x`.
fn dashed_vertical(
    prims: &mut Vec<ScenePrim>,
    x: f32,
    [top, bottom]: [f32; 2],
    ink: PremultipliedRgba,
) {
    const DASH_PX: f32 = 2.0;
    const GAP_PX: f32 = 1.5;
    let mut y = top;
    while y < bottom {
        let dash = [[x, y], [x, (y + DASH_PX).min(bottom)]];
        prims.push(ScenePrim::Segment(dash, stroke(0.9, ink)));
        y += DASH_PX + GAP_PX;
    }
}

/// The `[left, top, right, bottom]` box of `size` centred on `center`.
fn around(center: [f32; 2], size: [f32; 2]) -> [f32; 4] {
    let half = [size[0] * 0.5, size[1] * 0.5];
    [
        center[0] - half[0],
        center[1] - half[1],
        center[0] + half[0],
        center[1] + half[1],
    ]
}

fn lerp(start: f32, end: f32, t: f32) -> f32 {
    (1.0 - t) * start + t * end
}

fn rgba(rgb: [u8; 3], alpha: f32) -> PremultipliedRgba {
    let alpha = (finite_unit(alpha) * 255.0).round() as u8;
    rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha)
}

fn stroke(width: f32, ink: PremultipliedRgba) -> Stroke {
    Stroke {
        width,
        ink: Ink::Rgba(ink),
    }
}
