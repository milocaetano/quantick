//! The pointer's compass: what the two axes say about where the mouse is.
//!
//! The bars on this chart are cut by ticks, volume or dollars, not by the
//! clock. That is the whole point of the project — and it costs the trader the
//! one thing a time chart gives away for free, which is knowing *when* the
//! candle under the pointer happened. The grid cannot answer it, because the
//! grid is not evenly spaced in time; the time strip's labels answer it only
//! every few bars. So the pointer carries its own answer with it: a tick and a
//! value on each axis, following the mouse while it is over the chart and gone
//! the moment it leaves.
//!
//! It is deliberately *not* a crosshair. The crosshair tool draws two rules
//! across the canvas, which is a mode a trader arms to line two things up; this
//! is chrome that costs nothing to read and never crosses market data. The two
//! coexist by division of labour: the crosshair owns the cross, this owns the
//! axis tags, and the pointer render pass hands the price half over
//! while the crosshair is armed so one price can never be tagged twice.
//!
//! Two switches, one per axis, because the two answers are wanted separately:
//! a scalper reading a level wants the price and not the clock, and a trader
//! reconstructing a session wants the clock. Both live on `ChartLayer`, so
//! they persist, ride `QUANTICK_CHART_LAYERS` and appear in the layer menu
//! like every other layer — and each is also offered on its own axis's
//! right-click menu, which is where a trader looks for something about that
//! axis.
//!
//! **Paint from data.** Everything drawn here is described by
//! [`PointerReadout`], produced by [`readout`], and laid out as paint lists
//! the window only blits: [`price_mark`] and [`time_mark`]. The control
//! plane's cursor scope answers from the same resolver, so a client and a
//! trader are never told two different bars.
use crate::constants::TIME_LABEL_FONT_PX;
use crate::day_turn::pointer_time_fitting;
use crate::flow_geometry::FlowRect;
use crate::geometry::{PriceScale, chip_centre};
use crate::indicator_scene::SceneLayer;
use crate::pane_series::PointerBar;
use crate::price_tag::{self, TimeChip, price_text};
use crate::time_marks::{calendar_label_sample, fmt_pointer_time};
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};
use quantick_engine::civil::TzOffset;

/// How far the tick leading into a tag reaches out of the chart, in pixels.
///
/// Short on purpose: it exists to join the pointer's height to the chip
/// beside it, so the eye does not have to measure. Longer would draw a second
/// gridline the chart never asked for.
const TICK_PX: f32 = 5.0;

/// Padding around a tag's text, in pixels — the last-price chip's own, so the
/// three marks that can share this axis are the same size.
const TAG_PAD: [f32; 2] = [price_tag::TAG_PAD_X_PX, 1.0];

/// Corner radius of a tag.
const TAG_ROUNDING: f32 = 2.0;

/// What the axes have to say about the pointer's position.
///
/// The price is unconditional and the time is not, and that asymmetry is the
/// honest one rather than an omission: a height on the price axis *is* a
/// price, whatever is drawn at it, while a time belongs to a bar. Past the
/// newest bar there is none, and on a tick or volume chart no interval to add
/// either, so nothing is marked rather than a clock being extrapolated that
/// the tape never wrote.
///
/// Both halves describe the world and neither is gated on a switch: a mark
/// being off is not a statement about what is under the pointer. The switches
/// decide what is *painted*, in [`PointerCompass::resolve`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerReadout {
    /// Where the pointer is, in screen pixels.
    pub position: [f32; 2],
    /// The price at the pointer's height on this pane's price scale.
    pub price: f64,
    /// The decimals that scale writes its prices in.
    pub decimals: u32,
    /// The scale itself, whose gutter may be closed.
    pub scale: PriceScale,
    /// The bar under the pointer, when one is there.
    pub bar: Option<PointerBar>,
}

/// Resolve the pointer against the geometry a frame is painting.
///
/// `chart` is the candles' own area — which the live lane is part of, since it
/// shares the price axis, and the indicator band below is not, since it does
/// not. That is also as far as the pointer is reported: the pane learns where
/// the mouse is from its own canvas response, so a pointer over an indicator
/// pane is `None` here and gets no compass.
///
/// A pointer outside `chart`, or absent entirely, answers `None`: that is what
/// makes both marks disappear when the mouse leaves rather than freezing where
/// it was last seen.
#[must_use]
pub fn readout(
    pointer: Option<[f32; 2]>,
    chart: FlowRect,
    scale: &PriceScale,
    bar: Option<PointerBar>,
) -> Option<PointerReadout> {
    let position @ [x, y] = pointer?;
    let inside = chart.left <= x && x <= chart.right && chart.top <= y && y <= chart.bottom;
    inside.then(|| PointerReadout {
        position,
        price: scale.price_at(y),
        decimals: scale.decimals(),
        scale: *scale,
        bar,
    })
}

/// What the pointer's compass will draw this frame, and where.
///
/// One decision, read twice: the axes consult it before labelling themselves
/// so they can leave the coordinate alone, and the paint pass draws exactly
/// what it says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerCompass {
    pub readout: PointerReadout,
    /// The price half is drawn — its layer is on, the pointer is over the
    /// price band, and the crosshair is not already writing one.
    pub price: bool,
    /// The time half is drawn — its layer is on and a bar is under the
    /// pointer.
    pub time: bool,
}

impl PointerCompass {
    /// `price_owned` is true while another mark (the armed crosshair, an
    /// aiming order) already writes the pointer's price on the axis.
    #[must_use]
    pub fn resolve(
        pointer: Option<[f32; 2]>,
        chart: FlowRect,
        scale: &PriceScale,
        bar: Option<PointerBar>,
        [price_on, time_on]: [bool; 2],
        price_owned: bool,
    ) -> Option<Self> {
        if !price_on && !time_on {
            return None;
        }
        let readout = readout(pointer, chart, scale, bar)?;
        Some(Self {
            price: price_on && !price_owned,
            time: time_on && readout.bar.is_some(),
            readout,
        })
    }
}

/// The rows a price tag at `y` takes on the axis of `chart`, `two_lines` when it
/// carries the forming bar's progress: what a round number stands aside for.
/// None off the chart, where no tag is drawn.
pub fn tag_claims(
    chart: FlowRect,
    y: f32,
    two_lines: bool,
    measure: &dyn TextMeasure,
) -> impl Iterator<Item = f32> + use<> {
    let height = |size| measure.measure("0", FontRole::ChartAxis, size)[1];
    let label = height(crate::constants::AXIS_LABEL_FONT_PX);
    let second = two_lines.then(|| height(price_tag::SECOND_LINE_PX));
    let stands = (chart.top..=chart.bottom).contains(&y);
    let rows = price_tag::price_tag_claims(y, label, second, chart.bottom);
    rows.filter(move |_| stands)
}

/// Where the pointer's time chip will sit on `strip`, how wide it is, and
/// its text: the full tag, or below a day the widest shorter true form that
/// fits a strip too narrow for it.
///
/// Asked by the strip before it writes its own labels and by the paint that
/// puts the chip there, so the coordinate an axis stands aside for and the one
/// a chip lands on are the same number by construction. `None` when there is
/// no bar under the pointer and therefore no chip.
#[must_use]
pub fn time_tag(
    strip: FlowRect,
    readout: &PointerReadout,
    tz: TzOffset,
    measure: &dyn TextMeasure,
) -> Option<(TimeChip, String)> {
    let bar = readout.bar?;
    let full = fmt_pointer_time(bar.open_time_unix_ms, bar.interval_ms, tz);
    let full_width = measure.measure(&full, FontRole::ChartAxis, TIME_LABEL_FONT_PX)[0];
    // Monospace: one character of the full tag measures every shorter form.
    let char_width = full_width / full.chars().count().max(1) as f32;
    let room = strip.width() - 2.0 * TAG_PAD[0];
    let fits = |text: &str| text.chars().count() as f32 * char_width <= room;
    let text = match bar.interval_ms.and_then(calendar_label_sample) {
        Some(_) => full,
        None => pointer_time_fitting(bar.open_time_unix_ms, tz, fits),
    };
    let width = text.chars().count() as f32 * char_width;
    // Flush left where even the shortest form overflows; the paint clips it.
    let padded = width + 2.0 * TAG_PAD[0];
    let centre = chip_centre(readout.position[0], padded, strip.left, strip.right);
    Some((TimeChip { centre, width }, text))
}

/// The pointer's price on the price axis: a tick out of the canvas and the
/// chip it leads to, in the `axes` palette.
///
/// The tick is what makes the chip readable as *the pointer's* rather than as
/// one more axis label: it joins the height the mouse is at to the number
/// beside it, over the six pixels of gutter between them. Beside a closed
/// gutter the chip stands at the pointer's height inside the plot, no tick.
#[must_use]
pub fn price_mark(
    axis_x: f32,
    readout: &PointerReadout,
    axes: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let y = readout.position[1];
    let tag = crate::axis_scene::Tag {
        text: price_text(readout.price, readout.decimals),
        second: None,
        fill: axes.color(Token::TagBg),
        ink: axes.color(Token::TextPrimary),
        inside: false,
        edge: None,
    };
    let tag = tag.beside(&readout.scale, axes, axes.color(Token::TextPrimary));
    let mut prims = Vec::new();
    if !tag.inside {
        prims.push(tick([axis_x, y], [axis_x + TICK_PX, y]));
    }
    let foot = readout.scale.rows().1;
    prims.extend(crate::axis_scene::price_tag(
        axis_x,
        [y, foot],
        tag,
        measure,
    ));
    prims
}

/// The time of the bar under the pointer, on the bottom time strip: a tick
/// down from the strip's top rule and the chip it leads to, clipped to
/// `strip`. Nothing when no bar is under the pointer.
///
/// `strip` is the history segment of the time axis — the tape's segment past
/// the lane divider reads its own rolling window, not bar slots, so a bar time
/// has no business being written there.
///
/// The chip is clamped inside `strip` rather than hidden when it would
/// overhang, which is the opposite of the rule the periodic labels follow: a
/// label half in the gutter is noise nobody asked for, while this one is the
/// answer to a question the trader is asking right now by holding the mouse
/// where they are holding it.
#[must_use]
pub fn time_mark(
    strip: FlowRect,
    readout: &PointerReadout,
    tz: TzOffset,
    measure: &dyn TextMeasure,
) -> Option<SceneLayer> {
    let (TimeChip { centre, .. }, text) = time_tag(strip, readout, tz, measure)?;
    // Always the full instant, whatever density the strip's own labels are
    // written at. The strip drops seconds when it runs out of room for six
    // labels; there is only ever one of these, and a trader who points at a
    // bar to ask when it happened is asking to the second — or, on a day,
    // week or month chart, to the date. Shortened only when the strip is.
    let [width, height] = measure.measure(&text, FontRole::ChartAxis, TIME_LABEL_FONT_PX);
    let at = [
        centre - width / 2.0,
        (strip.top + strip.bottom) / 2.0 - height / 2.0,
    ];
    let min = [at[0] - TAG_PAD[0], at[1] - TAG_PAD[1]];
    let chip = [
        min[0],
        min[1],
        min[0] + (width + TAG_PAD[0] * 2.0),
        min[1] + (height + TAG_PAD[1] * 2.0),
    ];
    let prims = vec![
        tick([centre, strip.top], [centre, strip.top + TICK_PX]),
        ScenePrim::Rect(chip, TAG_ROUNDING, Ink::from(Token::TagBg)),
        ScenePrim::Text(TextRun {
            at,
            text,
            ink: Ink::from(Token::TextPrimary),
            align: Align::TopLeft,
            font: FontRole::ChartAxis,
            size: TIME_LABEL_FONT_PX,
        }),
    ];
    // Never past the strip: on one narrower than the chip, the chip starts at
    // its left edge and is cut at its right.
    Some(SceneLayer {
        clip: Some(strip),
        axes: true,
        prims,
    })
}

fn tick(from: [f32; 2], to: [f32; 2]) -> ScenePrim {
    ScenePrim::Segment(
        [from, to],
        Stroke {
            width: 1.0,
            ink: Ink::from(Token::TextPrimary),
        },
    )
}

#[cfg(test)]
#[path = "pointer_compass/golden_tests.rs"]
mod golden_tests;
