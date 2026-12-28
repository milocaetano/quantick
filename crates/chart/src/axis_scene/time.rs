//! The time axes: the candles' strip with its rule and labels, and the tape's
//! own axis under the live lane.
use super::{axis_ink, axis_rule, label_size, segment, text};
use crate::candle_pixels::crisp_or_point as crisp;
use crate::constants::TIME_LABEL_FONT_PX;
use crate::flow_geometry::FlowRect;
use crate::flow_scene::uncovered::BookStart;
use crate::indicator_scene::SceneLayer;
use crate::price_tag::{TAG_PAD_X_PX, TimeChip, time_claimed};
use crate::style::ChartStyle;
use crate::time_marks::{
    TimeMark, fmt_time,
    lane_axis::{LaneAxisLayout, TAPE_CLOCK_FORMAT},
};
use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure};
use quantick_appearance::{FontRole, ResolvedTheme, Token};
use quantick_engine::civil::TzOffset;
use quantick_orderflow::TapeAge;
use quantick_orderflow::projection::TapeHorizontalGeometry;

/// Type size of the axis under the tape.
pub const LANE_AXIS_FONT_PX: f32 = 10.0;

/// Breathing room between the tape's two axis labels, and between the warning
/// and the strip's own right edge.
pub const LANE_AXIS_GAP_PX: f32 = 8.0;

/// The reference size the time strip's labels are written and measured at.
#[must_use]
pub fn time_label_size(theme: &ResolvedTheme) -> f32 {
    label_size(theme, TIME_LABEL_FONT_PX, theme.chart_axes.time_label_size)
}

/// The candles' time strip this frame.
#[derive(Debug, Clone, Copy)]
pub struct TimeStrip<'a> {
    pub strip: FlowRect,
    /// The labels, as `time_marks::strip_marks` laid them out.
    pub marks: &'a [TimeMark],
    /// The pointer's chip and the last price's, which a label stands aside for.
    pub chips: [Option<TimeChip>; 2],
    pub style: &'a ChartStyle,
    pub pixels_per_point: f32,
    /// Where the candles end; the strip past it is the tape's.
    pub candles_right: f32,
    /// Where the book starts, which the strip names, and the zone it is in.
    pub book: Option<BookStart>,
    pub tz: TzOffset,
    /// Where the row is free from: past the layout button at its left end.
    pub free_from: f32,
}

/// The book-start tick's height.
const BOOK_TICK_PX: f32 = 6.0;

/// The strip's top rule and its labels, centred on their marks, and the time
/// the book starts under its line. A label that would share pixels with that
/// time, a chip or the layout button is left out, the time only for a chip.
pub fn time_strip(
    strip: &TimeStrip<'_>,
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let area = strip.strip;
    let rule = axis_rule(theme, strip.style, Token::TimeAxisRule);
    let (rule_y, width) = crisp(!theme.dark, area.top, strip.pixels_per_point);
    let mut prims = vec![segment(
        [area.left, rule_y],
        [area.right, rule_y],
        width,
        rule,
    )];
    let ink = axis_ink(theme);
    let size = time_label_size(theme);
    let y = (area.top + area.bottom) / 2.0;
    let book = strip.book.and_then(|start| {
        let words = format!("book from {}", fmt_time(start.from_ms, strip.tz));
        let width = measure.measure(&words, FontRole::ChartAxis, LANE_AXIS_FONT_PX)[0];
        let right = strip.candles_right.min(area.right);
        let left = area.left.max(strip.free_from);
        let (first, last) = (left + width / 2.0, right - width / 2.0);
        let centre = start.x.min(last).max(first);
        let chip = TimeChip { centre, width };
        let claimed = |chip: &Option<TimeChip>| time_claimed(*chip, centre, width);
        let fits = first <= last && !strip.chips.iter().any(claimed);
        fits.then_some((start.x, words, chip))
    });
    if let Some((x, words, chip)) = &book {
        let tick = [[*x, rule_y], [*x, rule_y + BOOK_TICK_PX]];
        prims.push(segment(tick[0], tick[1], width, ink));
        prims.push(text(
            [chip.centre, y],
            words.clone(),
            ink,
            Align::Centre,
            LANE_AXIS_FONT_PX,
        ));
    }
    let named = book.map(|(_, _, chip)| chip);
    for mark in strip.marks {
        let label = measure.measure(&mark.text, FontRole::ChartAxis, size)[0];
        let claimed = |chip: &Option<TimeChip>| time_claimed(*chip, mark.x, label);
        let under = strip.free_from > area.left && mark.x - label / 2.0 < strip.free_from;
        if under || strip.chips.iter().chain([&named]).any(claimed) {
            continue;
        }
        prims.push(text(
            [mark.x, y],
            mark.text.clone(),
            ink,
            Align::Centre,
            size,
        ));
    }
    prims
}

/// The tape's axis under the live lane this frame.
#[derive(Debug, Clone, Copy)]
pub struct LaneAxis {
    pub strip: FlowRect,
    pub window_ms: i64,
    pub tape_age: Option<TapeAge>,
    /// The live edge's instant, the zone and the tape's geometry, when the
    /// tape is the whole pane and its axis labels the tape's own clock.
    pub clock: Option<(i64, TzOffset, TapeHorizontalGeometry)>,
    /// Where the row is free from, as [`TimeStrip::free_from`].
    pub free_from: f32,
}

/// What the last price may take of the time `row` while the tape over `strip`, a free part of
/// it, is `lag`ging, its window and its age: the warning keeps its whole width.
#[must_use]
pub fn past_lag_warning(
    row: FlowRect,
    strip: Option<FlowRect>,
    lag: (i64, Option<TapeAge>),
    measure: &dyn TextMeasure,
) -> FlowRect {
    let words = quantick_orderflow::lane_lag_label(lag.0, lag.1);
    let end = strip.zip(words).map_or(row.left, |(strip, words)| {
        let width = measure.measure(&words, FontRole::ChartAxis, LANE_AXIS_FONT_PX)[0];
        strip.left + width + 2.0 * LANE_AXIS_GAP_PX + TAG_PAD_X_PX
    });
    FlowRect {
        left: row.left.max(end),
        ..row
    }
}

/// The lane's axis: the window caption centred on the strip, the tape's
/// clock where it has room, and the lag warning pinned to the right end.
///
/// Clipped to the strip, because both captions are sized from the text
/// rather than from the room: the tape's axis may run out of room; it may
/// not spill into the pane beside it.
pub fn lane_axis(lane: &LaneAxis, theme: &ResolvedTheme, measure: &dyn TextMeasure) -> SceneLayer {
    let strip = lane.strip;
    let font = |text: &str, size| measure.measure(text, FontRole::ChartAxis, size);
    // The warning is its own text, pinned to the right end of the strip, and
    // the window keeps the centre it has always had: one label growing a
    // suffix would re-centre itself every time a quiet stretch started and
    // ended.
    let warning = quantick_orderflow::lane_lag_label(lane.window_ms, lane.tape_age)
        .map(|lag| (font(&lag, LANE_AXIS_FONT_PX), lag));
    let window = format!(
        "tape · {}",
        quantick_orderflow::format_window_ms(lane.window_ms)
    );
    let window_size = font(&window, LANE_AXIS_FONT_PX);
    let layout = LaneAxisLayout::resolve(
        (strip.left, strip.right),
        window_size[0],
        warning.as_ref().map(|(size, _)| size[0]),
        LANE_AXIS_GAP_PX,
    )
    .past(lane.free_from);
    let centre_y = (strip.top + strip.bottom) / 2.0;
    let at = |x: f32, size: [f32; 2]| [x, centre_y - size[1] / 2.0];
    let ink = axis_ink(theme);
    let mut prims = Vec::new();
    if let Some(x) = layout.window_x {
        let corner = at(x, window_size);
        prims.push(text(corner, window, ink, Align::TopLeft, LANE_AXIS_FONT_PX));
    }
    if let Some((end_ms, tz, geometry)) = lane.clock {
        let label_w = font(TAPE_CLOCK_FORMAT.sample(), TIME_LABEL_FONT_PX)[0];
        for (x, label) in layout.tape_clock_marks(end_ms, lane.window_ms, tz, geometry, label_w) {
            prims.push(text(
                [x, centre_y],
                label,
                ink,
                Align::Centre,
                TIME_LABEL_FONT_PX,
            ));
        }
    }
    if let (Some((size, lag)), Some(x)) = (warning, layout.warning_x) {
        let warn = Ink::from(Token::Warn);
        prims.push(text(
            at(x, size),
            lag,
            warn,
            Align::TopLeft,
            LANE_AXIS_FONT_PX,
        ));
    }
    SceneLayer {
        clip: Some(strip),
        axes: true,
        prims,
    }
}
