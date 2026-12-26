//! The chart's axes as paint lists: the price grid and its labels, the
//! last-price line and chip, the crosshair, the axis tags a drawing declares,
//! the time strip and the tape's own axis.
//!
//! Every position, colour and string is decided here. The window's scene
//! painter only blits the list, with the axis palette supplying the fonts, so
//! a theme colour the axis owns travels as a [`Token`] and a colour another
//! surface or the chart style owns travels as resolved bytes.
use crate::bar_progress::BarProgressReading;
use crate::candle_pixels::crisp_or_point as crisp;
use crate::constants::{AXIS_LABEL_FONT_PX, AXIS_LABEL_GAP_PX};
use crate::flow_geometry::FlowRect;
use crate::geometry::{PriceScale, nice_ticks};
use crate::price_tag::{self, RowChip, TAG_PAD_Y_PX, TAG_ROUNDING, claimed, price_text};
use crate::style::{CandleStyle, ChartStyle};
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Inheritance, PremultipliedRgba, ResolvedTheme, Token};
use quantick_appearance::{color, contrast};
use rust_decimal::prelude::ToPrimitive as _;

mod time;
pub(crate) use time::LANE_AXIS_FONT_PX;
pub use time::{LaneAxis, TimeStrip, lane_axis, time_label_size, time_strip};

/// Alpha of the last-price line: legible at a glance without competing with a
/// candle or a bubble for attention.
pub const LAST_PRICE_LINE_ALPHA: f32 = 0.55;

/// Dash length, in pixels, of the last-price line. Dashed so it never reads as
/// a level someone drew.
pub const LAST_PRICE_DASH_PX: f32 = 4.0;

/// See [`LAST_PRICE_DASH_PX`].
pub const LAST_PRICE_GAP_PX: f32 = 4.0;

/// Where the price axis stands this frame.
#[derive(Debug, Clone, Copy)]
pub struct PriceAxis<'a> {
    /// The candles' own area, the live strip included.
    pub chart: FlowRect,
    /// The gutter's left edge: the chart's right edge, or the live strip's
    /// while the strip sits between them.
    pub axis_x: f32,
    /// The gutter's prices, and the decimals they are written in.
    pub scale: &'a PriceScale,
}

/// What the price grid is drawn with this frame.
#[derive(Debug, Clone, Copy)]
pub struct GridLook<'a> {
    pub style: &'a ChartStyle,
    /// An order-flow pane, whose grid keeps its raw price coordinates.
    pub flow: bool,
    /// Where the time labels stand this frame; empty while the time grid is off.
    pub time_grid_xs: &'a [f32],
    pub pixels_per_point: f32,
}

/// The price gridlines, their labels and the axis's dividing rule.
///
/// A label stands aside where one of `claims` (a chip's height) lands on
/// it, and where it would be cut by the pane's edge; the line is drawn
/// either way, since a gridline under a chip is still the grid. A closed
/// gutter writes no label: each line ends in a short ruler tick on the strip,
/// and [`strip_numbers`] writes the prices while the pointer is on the strip.
pub fn grid(
    axis: &PriceAxis<'_>,
    look: &GridLook<'_>,
    theme: &ResolvedTheme,
    claims: impl Iterator<Item = f32> + Clone,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let PriceAxis {
        chart,
        axis_x,
        scale,
    } = *axis;
    let mut prims = Vec::new();
    // Light draws a theme-owned candle grid on whole device pixels, as
    // TradingView does; a grid the trader coloured keeps its coordinates.
    let snap = !theme.dark && !look.flow && look.style.ownership.grid == Inheritance::Theme;
    let line = |at: f32| crisp(snap, at, look.pixels_per_point);
    if let Some([r, g, b, a]) = look.style.canvas.time_grid_rgba() {
        let ink = Ink::Rgba(color::rgba_unmultiplied(r, g, b, a));
        for &x in look.time_grid_xs {
            let (x, width) = line(x);
            prims.push(segment([x, chart.top], [x, chart.bottom], width, ink));
        }
    }
    let ink = axis_ink(theme);
    let (lo, hi) = scale.range();
    let (size, label_height) = price_label(theme, measure);
    let grid_ink = Ink::Rgba(grid_rgba(look.style));
    for tick in price_grid_ticks(theme, lo, hi, chart.bottom - chart.top) {
        let y = scale.y(tick);
        if y < chart.top || y > chart.bottom {
            continue;
        }
        let (line_y, width) = line(y);
        prims.push(segment(
            [chart.left, line_y],
            [chart.right, line_y],
            width,
            grid_ink,
        ));
        if scale.inside_tags().is_some() {
            let end = axis_x + price_tag::RULER_TICK_PX;
            prims.push(segment([axis_x, line_y], [end, line_y], width, ink));
            continue;
        }
        if !has_label_room(chart, y, label_height, claims.clone()) {
            continue;
        }
        prims.push(text(
            [axis_x + AXIS_LABEL_GAP_PX, y],
            price_text(tick, scale.decimals()),
            ink,
            Align::Left,
            size,
        ));
    }
    let rule = axis_rule(theme, look.style, Token::PriceAxisRule);
    let (rule_x, width) = crisp(!theme.dark, axis_x, look.pixels_per_point);
    prims.push(segment(
        [rule_x, chart.top],
        [rule_x, chart.bottom],
        width,
        rule,
    ));
    prims
}

/// The grid's prices over the plot's right edge, ending at a closed gutter's
/// strip: the numbers [`grid`] leaves out there, written while the pointer is on
/// the strip. They take no width and stand aside where a label of the grid does.
/// Each stands on a plate of `ground`, the colour the plot is painted on, in the
/// axis ink moved as far as it takes to read there: the order-flow plot is dark
/// under a light theme too. Nothing beside an open gutter, which holds its own.
pub fn strip_numbers(
    axis: &PriceAxis<'_>,
    ground: PremultipliedRgba,
    theme: &ResolvedTheme,
    claims: impl Iterator<Item = f32> + Clone,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let PriceAxis {
        chart,
        axis_x,
        scale,
    } = *axis;
    if scale.inside_tags().is_none() {
        return Vec::new();
    }
    let (lo, hi) = scale.range();
    let (size, height) = price_label(theme, measure);
    // A plot that paints no background shows the theme's canvas.
    let ground = contrast::over(ground, theme.color(Token::Canvas));
    let ink = contrast::legible_at(
        theme.color(axis_token(theme)),
        ground,
        contrast::MIN_BARE_TEXT_CONTRAST,
    );
    let half = height / 2.0 + TAG_PAD_Y_PX;
    let ticks = price_grid_ticks(theme, lo, hi, chart.bottom - chart.top).into_iter();
    ticks
        .map(|tick| (tick, scale.y(tick)))
        .filter(|&(_, y)| has_label_room(chart, y, height, claims.clone()))
        .flat_map(|(tick, y)| {
            let price = price_text(tick, scale.decimals());
            let right = axis_x - price_tag::TAG_PAD_X_PX;
            let width = measure.measure(&price, FontRole::ChartAxis, size)[0];
            let left = right - width - price_tag::TAG_PAD_X_PX;
            let plate = [left, y - half, axis_x, y + half];
            [
                ScenePrim::Rect(plate, TAG_ROUNDING, Ink::Rgba(ground)),
                text([right, y], price, Ink::Rgba(ink), Align::Right, size),
            ]
        })
        .collect()
}

/// The size a grid price is written at and the height it takes. Measured once a
/// frame: every label on this axis is one line of the same font, and the chips
/// on it are the same font and padding, so one extent answers for both.
fn price_label(theme: &ResolvedTheme, measure: &dyn TextMeasure) -> (f32, f32) {
    let size = label_size(theme, AXIS_LABEL_FONT_PX, theme.chart_axes.price_label_size);
    (size, measure.measure("0", FontRole::ChartAxis, size)[1])
}

/// Whether a grid price `height` tall is written at `y`: clear of every claimed
/// chip, and whole on the pane. Half off it reads as clipped, not as a price:
/// TradingView keeps only the labels whose whole text fits.
fn has_label_room(chart: FlowRect, y: f32, height: f32, claims: impl Iterator<Item = f32>) -> bool {
    let half = height / 2.0;
    (chart.top + half..=chart.bottom - half).contains(&y) && !claimed(y, height, height, claims)
}

/// The last price of `bar` and the row its tag stands on, `None` off the chart.
fn last_price_row(
    chart: FlowRect,
    scale: &PriceScale,
    bar: &quantick_engine::Bar,
) -> Option<(f64, f32)> {
    let price = bar.close.to_f64()?;
    let y = scale.y(price);
    (chart.top..=chart.bottom)
        .contains(&y)
        .then_some((price, y))
}

/// The dashed last-price line across the chart and the chip it ends in,
/// carrying the forming bar's `progress` under the price when that is on.
/// Nothing when the close is off the pane. Beside a closed gutter the line ends
/// in an arrow on the strip, and the number is in the time row ([`LastPrice`]).
///
/// `surface` is the pane's own palette: the chip wears its candle colours.
pub fn last_price(
    axis: &PriceAxis<'_>,
    bar: &quantick_engine::Bar,
    progress: Option<BarProgressReading>,
    candles: &CandleStyle,
    surface: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let PriceAxis {
        chart,
        axis_x,
        scale,
    } = *axis;
    let Some((price, y)) = last_price_row(chart, scale, bar) else {
        return Vec::new();
    };
    let color = last_price_color(bar, candles, surface);
    // Runs through the live strip when one is shown (`axis_x` then sits past
    // it): the depth silhouette is read against this exact line.
    let mut prims = vec![ScenePrim::Dashed(
        vec![[chart.left, y], [axis_x, y]],
        Stroke {
            width: 1.0,
            ink: Ink::Rgba(color.gamma_multiply(LAST_PRICE_LINE_ALPHA)),
        },
        LAST_PRICE_DASH_PX,
        LAST_PRICE_GAP_PX,
    )];
    if scale.inside_tags().is_some() {
        prims.push(price_tag::strip_arrow(axis_x, y, chart, color.into()));
        return prims;
    }
    let tag = Tag {
        text: price_text(price, scale.decimals()),
        second: progress.map(|reading| (reading.tag_text(), scale.tag_room())),
        fill: color,
        ink: surface.color(Token::ChipInk),
        inside: false,
        edge: None,
    };
    price_tag_into(&mut prims, axis_x, [y, chart.bottom], tag, measure);
    prims
}

/// What one frame shows of the newest bar's close, and what stands aside for it.
#[derive(Debug, Clone, PartialEq)]
pub struct LastPrice {
    /// The heights its mark takes on the price axis, its price's own first; none
    /// while it is off the plot.
    pub claims: Vec<f32>,
    /// Its number in the time row, while a closed gutter has no tag for it.
    pub chip: Option<RowChip>,
    /// The line, its mark and the chip.
    pub prims: Vec<ScenePrim>,
    /// When the bar's progress next reads otherwise, while it is shown.
    pub repaint_after_ms: Option<i64>,
}

impl LastPrice {
    /// The close of `bar` on `axis`, its `progress` with it, over a time `row` that
    /// reaches the pane's own right edge.
    pub fn of(
        axis: &PriceAxis<'_>,
        row: FlowRect,
        (bar, progress): (&quantick_engine::Bar, Option<BarProgressReading>),
        candles: &CandleStyle,
        surface: &ResolvedTheme,
        pixels_per_point: f32,
        measure: &dyn TextMeasure,
    ) -> Self {
        let reading = (bar, progress);
        let place = (axis.scale, row);
        let chip = last_price_chip(place, reading, candles, surface, pixels_per_point, measure);
        let row = last_price_row(axis.chart, axis.scale, bar);
        // The tag grows down a row for the progress; a closed gutter's arrow never.
        let two_lines = progress.is_some() && axis.scale.inside_tags().is_none();
        let claims = |(_, y)| crate::pointer_compass::tag_claims(axis.chart, y, two_lines, measure);
        let mut prims = last_price(axis, bar, progress, candles, surface, measure);
        prims.extend(chip.iter().flat_map(|chip| chip.prims.iter().cloned()));
        Self {
            claims: row.into_iter().flat_map(claims).collect(),
            repaint_after_ms: (progress.filter(|_| !prims.is_empty()))
                .and_then(|reading| reading.repaint_after_ms()),
            chip,
            prims,
        }
    }
}

/// The last price of `bar` and its `progress` in the time `row` under a closed
/// gutter's plot, in the colours of the tag an open one wears; nothing beside an
/// open gutter. It stands there whatever part of the chart is in view.
fn last_price_chip(
    (scale, row): (&PriceScale, FlowRect),
    (bar, progress): (&quantick_engine::Bar, Option<BarProgressReading>),
    candles: &CandleStyle,
    surface: &ResolvedTheme,
    pixels_per_point: f32,
    measure: &dyn TextMeasure,
) -> Option<RowChip> {
    scale.inside_tags()?;
    let price = price_text(bar.close.to_f64()?, scale.decimals());
    let texts = (price, progress.map(|reading| reading.tag_text()));
    let inks = [
        last_price_color(bar, candles, surface),
        surface.color(Token::ChipInk),
    ];
    RowChip::in_row(row, texts, inks, pixels_per_point, measure)
}

/// The colour of `bar`'s last price. Same predicate the candle uses, so the chip
/// and the bar it reports can never disagree about direction; the colours are the
/// theme's choice.
fn last_price_color(
    bar: &quantick_engine::Bar,
    candles: &CandleStyle,
    surface: &ResolvedTheme,
) -> PremultipliedRgba {
    let up = crate::style::is_bullish(bar);
    let [r, g, b] = price_tag::last_price_rgb(surface, candles, up);
    PremultipliedRgba::from_rgb(r, g, b)
}

/// The crosshair's two rules through the pointer and its price tag on the
/// axis, unless `priced` is off; nothing while the pointer is off the chart.
///
/// The rules wear the pane's `surface` palette and the tag the axis's.
pub fn crosshair(
    axis: &PriceAxis<'_>,
    (pointer, priced): ([f32; 2], bool),
    axes: &ResolvedTheme,
    surface: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let PriceAxis {
        chart,
        axis_x,
        scale,
    } = *axis;
    let [x, y] = pointer;
    if !(chart.left <= x && x <= chart.right && chart.top <= y && y <= chart.bottom) {
        return Vec::new();
    }
    let ink = Ink::Rgba(surface.color(Token::TextFaint));
    // The level rule reaches the axis through the live strip when one is
    // shown, so the cursor height can be read against the depth silhouette.
    let mut prims = vec![
        segment([x, chart.top], [x, chart.bottom], 1.0, ink),
        segment([chart.left, y], [axis_x, y], 1.0, ink),
    ];
    if !priced {
        return prims;
    }
    let tag = Tag {
        text: price_text(scale.price_at(y), scale.decimals()),
        second: None,
        fill: axes.color(Token::TagBg),
        ink: axes.color(Token::CrosshairInk),
        inside: false,
        edge: None,
    };
    let tag = tag.beside(scale, axes, axes.color(Token::TextPrimary));
    price_tag_into(&mut prims, axis_x, [y, chart.bottom], tag, measure);
    prims
}

/// One price a drawing declares on the axis: its height, its value and the
/// drawing's own colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisLevel {
    pub y: f32,
    pub price: f64,
    pub color: PremultipliedRgba,
}

/// The drawings' levels as tags in their own colour, in the last-price
/// chip's language: a price this chart is telling you about, at the height
/// it sits. Levels off the pane are skipped.
pub fn level_tags(
    axis: &PriceAxis<'_>,
    levels: impl IntoIterator<Item = AxisLevel>,
    surface: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    for level in levels {
        if level.y < axis.chart.top || level.y > axis.chart.bottom {
            continue;
        }
        // The ink is computed rather than borrowed from the last-price chip:
        // a drawing wears whatever the trader picked, dark navy included. A
        // theme without label plates paints the price over the axis instead.
        let (fill, ink) = surface.drawing_tag_paint(level.color);
        let tag = Tag {
            text: price_text(level.price, axis.scale.decimals()),
            second: None,
            fill,
            ink,
            inside: false,
            edge: None,
        };
        let tag = tag.beside(axis.scale, surface, surface.legible_drawing(level.color));
        price_tag_into(
            &mut prims,
            axis.axis_x,
            [level.y, axis.chart.bottom],
            tag,
            measure,
        );
    }
    prims
}

/// What a price tag says and wears.
#[derive(Debug, Clone, PartialEq)]
pub struct Tag {
    pub text: String,
    /// A second line under the price, one point smaller, on the same chip,
    /// and the width the gutter has for it.
    pub second: Option<(String, f32)>,
    /// Transparent draws no chip, only the text.
    pub fill: PremultipliedRgba,
    pub ink: PremultipliedRgba,
    /// Written inside the plot, ending at the axis, instead of in the gutter.
    pub inside: bool,
    /// A hairline round the chip.
    pub edge: Option<PremultipliedRgba>,
}

impl Tag {
    /// This tag as the gutter of `scale` takes it: as it is, or beside a closed
    /// one inside the plot, outlined in `ink` on `theme`'s ground, since the
    /// last price is the one filled tag there.
    #[must_use]
    pub fn beside(self, scale: &PriceScale, theme: &ResolvedTheme, ink: PremultipliedRgba) -> Self {
        if scale.inside_tags().is_none() {
            return self;
        }
        Self {
            fill: theme.color(Token::Canvas),
            ink,
            inside: true,
            edge: Some(ink),
            ..self
        }
    }
}

/// Write one value onto the price axis at height `y`: a chip carrying the
/// tag's text, the price centred on `y` and the chip growing down for a
/// second line. A second line too wide for the gutter is set smaller. Beside a
/// closed gutter the chip ends at the axis instead of starting there. It stands
/// higher where it would hang past `foot`, the last row of its plot: the time row
/// under it belongs to the times.
///
/// The one owner of where a price sits on this axis: the last-price chip,
/// the crosshair's tag, a drawing's and the pointer's all come through here.
pub fn price_tag(
    axis_x: f32,
    [y, foot]: [f32; 2],
    tag: Tag,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    price_tag_into(&mut prims, axis_x, [y, foot], tag, measure);
    prims
}

fn price_tag_into(
    prims: &mut Vec<ScenePrim>,
    axis_x: f32,
    [y, foot]: [f32; 2],
    tag: Tag,
    measure: &dyn TextMeasure,
) {
    let [width, height] = measure.measure(&tag.text, FontRole::ChartAxis, AXIS_LABEL_FONT_PX);
    let under = tag.second.map(|(line, room)| {
        let full = measure.measure(&line, FontRole::ChartAxis, price_tag::SECOND_LINE_PX);
        match price_tag::second_line_font_px(full[0], room) {
            size if size < price_tag::SECOND_LINE_PX => {
                let fitted = measure.measure(&line, FontRole::ChartAxis, size);
                (line, size, fitted)
            }
            size => (line, size, full),
        }
    });
    let [under_w, under_h] = under.as_ref().map_or([0.0, 0.0], |(_, _, size)| *size);
    let size = [width.max(under_w), height + under_h];
    let pad = [price_tag::TAG_PAD_X_PX, TAG_PAD_Y_PX];
    let left = if tag.inside {
        axis_x - pad[0] - size[0]
    } else {
        axis_x + AXIS_LABEL_GAP_PX
    };
    // Half the edge is painted outside the plate it outlines.
    let edge = tag.edge.map(|ink| Stroke {
        width: 1.0,
        ink: Ink::Rgba(ink),
    });
    let foot = foot - edge.map_or(0.0, |edge| edge.width / 2.0);
    let y = price_tag::tag_row(y, height, size[1] + pad[1], foot);
    let at = [left, y - height / 2.0];
    let min = [at[0] - pad[0], at[1] - pad[1]];
    let chip = [
        min[0],
        min[1],
        min[0] + (size[0] + pad[0] * 2.0),
        min[1] + (size[1] + pad[1] * 2.0),
    ];
    if tag.fill.a() > 0 {
        let fill = Ink::Rgba(tag.fill);
        prims.push(match edge {
            Some(_) => ScenePrim::Plate(chip, [TAG_ROUNDING; 4], fill, edge),
            None => ScenePrim::Rect(chip, TAG_ROUNDING, fill),
        });
    }
    let ink = Ink::Rgba(tag.ink);
    let under_at = [at[0], at[1] + height];
    prims.push(text(at, tag.text, ink, Align::TopLeft, AXIS_LABEL_FONT_PX));
    if let Some((line, size, _)) = under {
        prims.push(text(under_at, line, ink, Align::TopLeft, size));
    }
}

/// The price gridlines: a steady spacing when the theme sets one, else the
/// fixed ask of eight lines Dark has always drawn.
#[must_use]
pub fn price_grid_ticks(theme: &ResolvedTheme, lo: f64, hi: f64, height_px: f32) -> Vec<f64> {
    match theme.chart_axes.price_line_spacing {
        Some(spacing) => crate::price_grid::ticks(lo, hi, height_px, spacing),
        None => nice_ticks(lo, hi, 8),
    }
}

/// The chart style's gridline colour; transparent while the grid is off.
#[must_use]
pub fn grid_rgba(style: &ChartStyle) -> PremultipliedRgba {
    style
        .canvas
        .grid_rgba()
        .map_or(color::TRANSPARENT, |[r, g, b, a]| {
            color::rgba_unmultiplied(r, g, b, a)
        })
}

/// The reference size that sets the axis font at the theme's `fixed` points,
/// when it fixes one, else `reference` itself.
fn label_size(theme: &ResolvedTheme, reference: f32, fixed: Option<f32>) -> f32 {
    fixed.map_or(reference, |points| {
        points / theme.typography.scale(FontRole::ChartAxis)
    })
}

/// Light themes write axis labels in their own ink; Dark keeps `text_muted`.
pub(crate) fn axis_ink(theme: &ResolvedTheme) -> Ink {
    Ink::from(axis_token(theme))
}

fn axis_token(theme: &ResolvedTheme) -> Token {
    if theme.dark {
        Token::TextMuted
    } else {
        Token::AxisInk
    }
}

/// Light themes rule their axes in their own colours; Dark rules them in the
/// chart grid's, so its rules come and go with the grid switch.
fn axis_rule(theme: &ResolvedTheme, style: &ChartStyle, token: Token) -> Ink {
    if theme.dark {
        Ink::Rgba(grid_rgba(style))
    } else {
        Ink::from(token)
    }
}

fn segment(from: [f32; 2], to: [f32; 2], width: f32, ink: Ink) -> ScenePrim {
    ScenePrim::Segment([from, to], Stroke { width, ink })
}

fn text(at: [f32; 2], text: String, ink: Ink, align: Align, size: f32) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text,
        ink,
        align,
        font: FontRole::ChartAxis,
        size,
    })
}

#[cfg(test)]
#[path = "axis_scene/golden_tests.rs"]
mod golden_tests;
