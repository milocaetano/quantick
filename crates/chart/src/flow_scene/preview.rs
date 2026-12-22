//! The deterministic sample the settings panel shows, as a scene: fixed
//! synthetic geometry drawn with the same vocabulary as the live chart, so a
//! slider can be tuned before a live snapshot exists.
//!
//! The two sample prints go through [`bubble`], never an approximation of it
//! — a preview that drew its own picture would send the trader tuning against
//! something the chart never produces.
//!
//! It intentionally does not construct market-domain records: persistent
//! walls, one aggression-aligned bite and one unattributed L2 reduction, so it
//! works before a live snapshot is available. Painted back to front: the frame
//! and grid, the resting walls, the price path, the two reductions, the sample
//! prints and the legend.

use super::bubble::{
    BubbleColors, BubbleMark, bubble, bubble_colors, bubble_radius, front_half_length, trail_rect,
};
use super::{rgba, stroke};
use crate::flow_geometry::FlowRect;
use quantick_appearance::FontRole;
use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::scene::{Align, Ink, Quads, ScenePrim, TextMeasure, TextRun};
use quantick_engine::Side;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::config::painting::{
    PREVIEW_LARGE_PRINT_SIZE, PREVIEW_MATCHED_FRACTION, PREVIEW_SMALL_PRINT_SIZE,
    PREVIEW_SUMMARY_BUY_SHARE,
};
use quantick_orderflow::config::theme::{
    OrderflowRenderStyle, Palette, finite_unit, heat_fill_parts,
};

/// The legend's and the title's font size, in points.
const TITLE_FONT_PX: f32 = 10.0;
const LEGEND_FONT_PX: f32 = 9.5;
const CORNER_RADIUS_PX: f32 = 4.0;

/// What the preview is drawn from: its box, the plot inside it and the
/// resolved look.
#[derive(Clone, Copy)]
pub struct PreviewInput<'a> {
    /// The whole preview, title and legend included.
    pub rect: FlowRect,
    /// The plot area every normalized coordinate maps into.
    pub chart: FlowRect,
    pub style: &'a OrderflowRenderStyle,
    pub palette: &'a Palette<PremultipliedRgba>,
    pub config: &'a HeatmapConfig,
    /// The room one 13-point chart label reserves under the legend's baseline.
    pub legend_gap: f32,
}

fn ink(color: PremultipliedRgba) -> Ink {
    Ink::Rgba(color)
}

fn box_of(rect: FlowRect) -> [f32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (1.0 - t) * a + t * b
}

impl PreviewInput<'_> {
    fn x(&self, t: f32) -> f32 {
        lerp(self.chart.left, self.chart.right, t)
    }

    fn y(&self, t: f32) -> f32 {
        lerp(self.chart.top, self.chart.bottom, t)
    }

    fn normalized_rect(&self, x0: f32, x1: f32, y0: f32, y1: f32) -> [f32; 4] {
        let chart = self.chart;
        [
            lerp(chart.left, chart.right, finite_unit(x0)),
            lerp(chart.top, chart.bottom, finite_unit(y0)),
            lerp(chart.left, chart.right, finite_unit(x1)),
            lerp(chart.top, chart.bottom, finite_unit(y1)),
        ]
    }
}

/// The settings preview, in paint order.
#[must_use]
pub fn preview(input: PreviewInput<'_>, measure: &dyn TextMeasure) -> Vec<ScenePrim> {
    let config = input.config;
    let mut prims = frame(&input);
    prims.push(resting_walls(&input, config.opacity));
    prims.push(price_path(&input));
    if config.show_aligned_depletion {
        aligned_bite(&mut prims, &input);
    }
    if config.show_unattributed_reductions {
        depth_only_pull(&mut prims, &input);
    }
    if config.show_aggressions {
        sample_prints(&mut prims, &input);
    }
    if config.show_legend {
        legend(&mut prims, &input, measure);
    }
    prims
}

/// Background, border, title and the faint horizontal grid.
fn frame(input: &PreviewInput<'_>) -> Vec<ScenePrim> {
    let (rect, palette) = (input.rect, input.palette);
    let canvas = PremultipliedRgba::from_premultiplied(input.style.canvas_background);
    let mut prims = vec![
        ScenePrim::Rect(box_of(rect), CORNER_RADIUS_PX, ink(canvas)),
        ScenePrim::RectStroke(
            box_of(rect),
            CORNER_RADIUS_PX,
            stroke(0.75, palette.legend_border),
        ),
    ];
    let title = TextRun {
        at: [rect.left + 9.0, rect.top + 7.0],
        text: "synthetic order-flow preview".to_owned(),
        ink: ink(palette.muted_text),
        align: Align::TopLeft,
        font: FontRole::ChartLabel,
        size: TITLE_FONT_PX,
    };
    prims.push(ScenePrim::FittedText(title, (rect.width() - 18.0).max(0.0)));
    for step in 1..5 {
        #[expect(clippy::cast_precision_loss, reason = "a grid step is a small count")]
        let y = input.y(step as f32 / 5.0);
        prims.push(ScenePrim::Segment(
            [[input.chart.left, y], [input.chart.right, y]],
            stroke(0.5, palette.preview_grid),
        ));
    }
    prims
}

/// Persistent walls on both sides of the book, in one mesh.
fn resting_walls(input: &PreviewInput<'_>, opacity: f32) -> ScenePrim {
    // Each tuple is `(y, height, x0, x1, intensity, side)`. Segment boundaries
    // make additions and reductions visible without animation or live data.
    let style = input.style;
    let mut quads = Quads::default();
    for (y, height, x0, x1, intensity, side) in crate::flow_words::preview::WALLS {
        let band = input.normalized_rect(x0, x1, y - height / 2.0, y + height / 2.0);
        // The chart's own pipeline, so the sample shows the look chosen.
        let opacity = opacity.clamp(0.0, 1.0);
        let Some((rgb, alpha)) = heat_fill_parts(style, side, intensity, intensity * opacity)
        else {
            continue;
        };
        let glow = [band[0], band[1] - 0.7, band[2], band[3] + 0.7];
        let glow_ink = rgba(rgb, alpha * style.edge_glow);
        quads.gradient_rect(glow, glow_ink, glow_ink);
        // Solid fill, matching the live heatmap's crisp bands.
        quads.gradient_rect(band, rgba(rgb, alpha), rgba(rgb, alpha));
    }
    ScenePrim::Quads(quads)
}

/// A subdued price path gives the liquidity/trade interaction context while
/// keeping the preview focused on the order-flow layers.
fn price_path(input: &PreviewInput<'_>) -> ScenePrim {
    let points = crate::flow_words::preview::PATH
        .into_iter()
        .map(|(x, y)| [input.x(x), input.y(y)])
        .collect();
    ScenePrim::Line(points, stroke(1.1, input.palette.preview_path))
}

/// A fade leaking right from `band`'s x, under a vertical cap `reach` past
/// the band on both ends.
fn reduction(
    prims: &mut Vec<ScenePrim>,
    input: &PreviewInput<'_>,
    (x, top, bottom): (f32, f32, f32),
    (fade, width, cap): (PremultipliedRgba, f32, f32),
    (line_width, line_color): (f32, PremultipliedRgba),
) {
    let mut quads = Quads::default();
    let right = (x + width).min(input.chart.right);
    quads.gradient_rect(
        [x, top, right, bottom],
        fade,
        PremultipliedRgba::from_premultiplied([0; 4]),
    );
    prims.push(ScenePrim::Quads(quads));
    prims.push(ScenePrim::Segment(
        [[x, top - cap], [x, bottom + cap]],
        stroke(line_width, line_color),
    ));
}

/// Aggression-aligned consumption front with a glow leaking into the
/// consumed side.
fn aligned_bite(prims: &mut Vec<ScenePrim>, input: &PreviewInput<'_>) {
    let consumption = input.palette.consumption;
    let (x, top, bottom) = (
        input.x(0.58),
        input.y(0.27 - 0.042 / 2.0),
        input.y(0.27 + 0.042 / 2.0),
    );
    reduction(
        prims,
        input,
        (x, top, bottom),
        (consumption.gamma_multiply(0.24), 14.0, 2.0),
        (1.6, consumption),
    );
}

/// Depth-only withdrawal: a calm violet fade with a thin cap.
fn depth_only_pull(prims: &mut Vec<ScenePrim>, input: &PreviewInput<'_>) {
    let depth_only = input.palette.depth_only;
    let (x, top, bottom) = (
        input.x(0.76),
        input.y(0.16 - 0.034 / 2.0),
        input.y(0.16 + 0.034 / 2.0),
    );
    reduction(
        prims,
        input,
        (x, top, bottom),
        (depth_only.gamma_multiply(0.42), 20.0, 1.0),
        (1.4, depth_only),
    );
}

/// Two prints at fixed normalized sizes, so every slider (radius range,
/// opacity, rim, front, trail, side offset) shows its effect here.
fn sample_prints(prims: &mut Vec<ScenePrim>, input: &PreviewInput<'_>) {
    let config = input.config;
    let bubbles = &input.style.bubbles;
    let colors = bubble_colors(input.palette, bubbles);
    let large = PreviewBubble {
        center: [input.x(0.58), input.y(0.27)],
        size: PREVIEW_LARGE_PRINT_SIZE,
        side: Side::Buy,
        linked_reduction: config.show_aligned_depletion,
        // With the closed-bar summary on, the large sample is what a
        // summarized bar actually produces: one mark, both sides.
        buy_share: if config.bubble_candle_summary {
            PREVIEW_SUMMARY_BUY_SHARE
        } else {
            1.0
        },
    };
    let small = PreviewBubble {
        center: [input.x(0.43), input.y(0.72)],
        size: PREVIEW_SMALL_PRINT_SIZE,
        side: Side::Sell,
        linked_reduction: false,
        buy_share: 0.0,
    };
    for print in [large, small] {
        preview_bubble(prims, print, input.chart.right, bubbles, &colors);
    }
}

/// One sample print in the settings preview.
#[derive(Debug, Clone, Copy)]
pub struct PreviewBubble {
    pub center: [f32; 2],
    /// Normalized print size, as the projection would report it.
    pub size: f32,
    pub side: Side,
    /// Whether this sample ate resting liquidity, so it shows the marks.
    pub linked_reduction: bool,
    /// Buy share of the sample, so a preview of the closed-bar summary shows
    /// the pie the chart would actually draw.
    pub buy_share: f32,
}

/// One preview print exactly the way the chart would draw it.
///
/// Everything past the trail goes through [`bubble`], the same function the
/// live chart uses: a preview that renders its own approximation would send
/// the user tuning sliders against a picture the chart never produces.
pub fn preview_bubble(
    prims: &mut Vec<ScenePrim>,
    print: PreviewBubble,
    right_edge: f32,
    bubbles: &quantick_orderflow::BubbleStyle,
    colors: &BubbleColors,
) {
    let PreviewBubble {
        center: [x, y],
        size,
        side,
        linked_reduction,
        buy_share,
    } = print;
    let lean = (finite_unit(buy_share) - 0.5) * 2.0;
    let center = [x, y + -lean * bubbles.side_offset];
    let radius = bubble_radius(size, bubbles.min_radius, bubbles.max_radius);
    if linked_reduction && bubbles.trail_length > 0.0 {
        // Consumption trail behind the bubble (drawn first so the fill sits on
        // top). On the chart this is batched across every bubble; here there
        // are two, so one mesh each costs nothing.
        let mut quads = Quads::default();
        quads.gradient_rect(
            trail_rect(
                center,
                front_half_length(radius, bubbles),
                bubbles.trail_length,
                right_edge,
            ),
            colors.trail.gamma_multiply(bubbles.trail_opacity),
            PremultipliedRgba::from_premultiplied([0; 4]),
        );
        prims.push(ScenePrim::Quads(quads));
    }
    bubble(
        prims,
        BubbleMark {
            center,
            radius,
            side,
            size,
            matched: linked_reduction.then_some(PREVIEW_MATCHED_FRACTION),
            buy_share,
            folded: 0,
        },
        bubbles,
        colors,
    );
}

/// The key under the sample: the heat ramp, the two sides and the two
/// reductions, as many as the width holds.
fn legend(prims: &mut Vec<ScenePrim>, input: &PreviewInput<'_>, measure: &dyn TextMeasure) {
    let (bounds, palette) = (input.rect, input.palette);
    let baseline = bounds.bottom - input.legend_gap;
    let mut x = bounds.left + 10.0;
    let width = |text: &str| measure.measure(text, FontRole::ChartLabel, LEGEND_FONT_PX)[0];
    let text = |at, text: &str| {
        ScenePrim::Text(TextRun {
            at,
            text: text.to_owned(),
            ink: ink(palette.legend_text),
            align: Align::Left,
            font: FontRole::ChartLabel,
            size: LEGEND_FONT_PX,
        })
    };
    prims.push(heat_ramp(input.style, [x, baseline - 4.0]));
    x += 39.0;
    let fitted = TextRun {
        at: [x, baseline],
        text: "liquidity".to_owned(),
        ink: ink(palette.legend_text),
        align: Align::Left,
        font: FontRole::ChartLabel,
        size: LEGEND_FONT_PX,
    };
    prims.push(ScenePrim::FittedText(fitted, bounds.right - x - 8.0));
    x += 54.0_f32.max(width("liquidity") + 8.0);

    for (color, label) in [(palette.buy, "buy"), (palette.sell, "sell")] {
        if x + 11.0 + width(label) > bounds.right {
            return;
        }
        prims.push(ScenePrim::Circle(
            [x + 4.0, baseline],
            4.0,
            ink(color.gamma_multiply(0.82)),
        ));
        prims.push(ScenePrim::Ring(
            [x + 4.0, baseline],
            4.0,
            stroke(0.75, color),
        ));
        prims.push(text([x + 11.0, baseline], label));
        x += 41.0_f32.max(width(label) + 19.0);
    }

    // On narrow settings windows the hover text remains the complete legend.
    if x + 200.0_f32.max(width("aligned depletion") + width("unattributed L2 reduction") + 26.0)
        > bounds.right
    {
        return;
    }
    for (color, label, advance) in [
        (
            palette.consumption,
            "aligned depletion",
            Some(105.0_f32.max(width("aligned depletion") + 17.0)),
        ),
        (palette.depth_only, "unattributed L2 reduction", None),
    ] {
        prims.push(ScenePrim::Segment(
            [[x + 3.0, baseline - 5.0], [x + 3.0, baseline + 5.0]],
            stroke(1.3, color),
        ));
        prims.push(text([x + 9.0, baseline], label));
        x += advance.unwrap_or(0.0);
    }
}

/// The thermal ramp swatch: eight steps from cold to hot.
fn heat_ramp(style: &OrderflowRenderStyle, [x, y]: [f32; 2]) -> ScenePrim {
    let (left, right, top, bottom) = (x, x + 34.0, y, y + 7.0);
    let mut quads = Quads::default();
    for index in 0..8_u8 {
        let t0 = f32::from(index) / 8.0;
        let t1 = f32::from(index + 1) / 8.0;
        quads.gradient_rect(
            [lerp(left, right, t0), top, lerp(left, right, t1), bottom],
            rgba(style.thermal_rgb(t0), 1.0),
            rgba(style.thermal_rgb(t1), 1.0),
        );
    }
    ScenePrim::Quads(quads)
}
