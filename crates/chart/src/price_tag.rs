//! The chips written on the chart's axes, as numbers: where one claims the
//! axis so a gridline label stands aside, how wide a price gutter its texts
//! ask for, and the size a price tag's second line is set at so the chip stays
//! inside it. The host lays the text out and paints; nothing here measures a
//! glyph.
use crate::constants::{
    AXIS_LABEL_FONT_PX, AXIS_LABEL_GAP_PX, FOLLOW_QUIET_SECONDS, TIME_LABEL_FONT_PX,
};
use crate::flow_geometry::FlowRect;
use crate::geometry::PriceScale;
use crate::style::CandleStyle;
use quantick_appearance::scene::{Align, Ink, ScenePrim, TextMeasure, TextRun};
use quantick_appearance::{AxisMetrics, FontRole, PremultipliedRgba, ResolvedTheme, Token};
use rust_decimal::Decimal;

/// The last-price chip's colour over a bar rising (`up`) or falling. Dark
/// wears the candle's own outline colour; a light theme, whose contours are
/// one dark ink, wears the theme's own pair, one per direction.
#[must_use]
pub fn last_price_rgb(theme: &ResolvedTheme, candles: &CandleStyle, up: bool) -> [u8; 3] {
    if theme.dark {
        return if up {
            candles.bull_outline
        } else {
            candles.bear_outline
        };
    }
    let token = if up {
        Token::LastPriceUp
    } else {
        Token::LastPriceDown
    };
    let [r, g, b, _] = theme.color(token).to_array();
    [r, g, b]
}

/// Padding either side of a tag's text, in pixels.
pub const TAG_PAD_X_PX: f32 = 3.0;

/// Padding above and below a tag's text, in pixels.
pub(crate) const TAG_PAD_Y_PX: f32 = 1.0;

/// Corner radius of a tag.
pub(crate) const TAG_ROUNDING: f32 = 2.0;

/// What stays blank between the widest tag and the pane's edge, in pixels: a
/// selected pane's 3 px border is painted over it, and the tag may not touch it.
pub const TAG_EDGE_PX: f32 = 5.0;

/// What a gutter keeps clear beside a tag's text.
pub(crate) const TAG_CLEAR_PX: f32 = AXIS_LABEL_GAP_PX + TAG_PAD_X_PX + TAG_EDGE_PX;

/// How much smaller a tag's second line is than its price, in points.
pub const SECOND_LINE_SMALLER_PT: f32 = 1.0;

/// The size a tag's second line is set at when it fits.
pub const SECOND_LINE_PX: f32 = AXIS_LABEL_FONT_PX - SECOND_LINE_SMALLER_PT;

/// The smallest a second line shrinks to so its chip stays in the gutter: the
/// widest line the progress formatter writes (`999.9K/999.9K`) fits at it in
/// the narrowest gutter [`AxisMetrics::price_gutter`] answers for a text.
pub const SECOND_LINE_MIN_PX: f32 = 5.0;

/// The width a closed price gutter is drawn at, whatever the font or theme: an
/// arrow and a pixel before its tip, so none reaches the newest candle.
pub const CLOSED_GUTTER_PX: f32 = ARROW_BODY_PX + ARROW_TIP_PX + 1.0;

/// How wide the price axis's arrow is at a closed one's edge, and on an open one's border.
pub const ARROW_ZONE_PX: f32 = 5.0;
pub const BORDER_ARROW_ZONE_PX: f32 = 8.0;

/// The 1 px line along an open gutter's border, where its arrow stands.
#[must_use]
pub fn border_line(gutter: FlowRect, ink: Token) -> ScenePrim {
    let right = gutter.left + 1.0;
    ScenePrim::Rect(
        [gutter.left, gutter.top, right, gutter.bottom],
        0.0,
        ink.into(),
    )
}

/// A closed gutter's hand from the pane's edge: its arrow, then 40 px that scale.
pub const CLOSED_GRAB_PX: f32 = ARROW_ZONE_PX + 40.0;

/// How far into a closed gutter the ruler tick of a value reaches, in pixels.
pub(crate) const RULER_TICK_PX: f32 = 3.0;

/// The length of a closed gutter's arrow, its body and its tip, and half its height.
const ARROW_BODY_PX: f32 = 5.0;
const ARROW_TIP_PX: f32 = 4.0;
const ARROW_HALF_PX: f32 = 6.5;

/// The arrow a price stands as on a closed gutter's strip at `axis_x`: it stays
/// inside the strip and points at the price's row, inside the rows of `plot`.
#[must_use]
pub fn strip_arrow(axis_x: f32, y: f32, plot: FlowRect, ink: Ink) -> ScenePrim {
    let right = axis_x + CLOSED_GUTTER_PX;
    let body = right - ARROW_BODY_PX;
    let [over, under] = [y - ARROW_HALF_PX, y + ARROW_HALF_PX];
    let points = [
        [body - ARROW_TIP_PX, y],
        [body, over],
        [right, over],
        [right, under],
        [body, under],
    ];
    let inside = points.map(|[x, y]| [x, y.max(plot.top).min(plot.bottom)]);
    ScenePrim::Polygon(inside.to_vec(), ink)
}

/// Whether `gutter`, as drawn, is closed. Half a point of slack: its width is
/// read back off two screen coordinates.
#[must_use]
pub fn is_closed(gutter: FlowRect) -> bool {
    gutter.right - gutter.left < CLOSED_GUTTER_PX + 0.5
}

/// Where the price axis takes the hand from: half its border arrow before an open gutter,
/// or while it is closed [`CLOSED_GRAB_PX`] in from the pane's edge.
#[must_use]
pub fn grab_left(gutter: FlowRect) -> f32 {
    if is_closed(gutter) {
        gutter.right - CLOSED_GRAB_PX
    } else {
        gutter.left - BORDER_ARROW_ZONE_PX / 2.0
    }
}

/// Whether `x`, on the plot, is the price axis's and no order's or drawing's.
#[must_use]
pub fn in_axis_grab(gutter: FlowRect, x: f32) -> bool {
    x >= grab_left(gutter)
}

impl PriceScale {
    /// The width the tags of this scale's gutter take inside the plot while the
    /// gutter is closed; `None` while it is open and holds them itself.
    #[must_use]
    pub fn inside_tags(&self) -> Option<f32> {
        let room = self.tag_room();
        (room < 0.0).then_some(-room)
    }

    /// The right edge `plot` leaves to what is pressed there, the order tags: its
    /// own, or while the gutter is closed clear of the band it is scaled from.
    /// Paint and press both ask this.
    #[must_use]
    pub fn clear_right(&self, plot: FlowRect) -> f32 {
        let taken = (self.inside_tags()).map_or(0.0, |_| CLOSED_GRAB_PX - CLOSED_GUTTER_PX);
        plot.right - taken
    }

    /// The left and right edge of the column this scale's tags stand in: its
    /// gutter from `left` to `right`, or while that is closed the plot beside it.
    #[must_use]
    pub fn tag_column(&self, left: f32, right: f32) -> (f32, f32) {
        self.inside_tags()
            .map_or((left, right), |tags| (left - tags, left))
    }
}

/// What the time row keeps free left of its pane's edge for the corner button,
/// and the height of the plates that stand in that row.
const ROW_CHIP_EDGE_PX: f32 = 31.0;
pub const ROW_PLATE_PX: f32 = 18.0;
/// How far the time labels' digits stand above the middle of their row: the line
/// they are centred by keeps room under them for tails no digit has.
const DIGITS_RISE_PX: f32 = 0.7;
/// Between the price and the bar's progress on the row's chip.
const ROW_CHIP_GAP_PX: f32 = 6.0;

/// The top and bottom of a plate centred on the digits written in the time row
/// `top` to `bottom`, in whole device pixels, `scale` of them to a point.
#[must_use]
pub fn row_plate([top, bottom]: [f32; 2], scale: f32) -> [f32; 2] {
    let height = (ROW_PLATE_PX * scale).round();
    let middle = f32::midpoint(top, bottom) - DIGITS_RISE_PX;
    let top = (middle * scale - height / 2.0).round();
    [top, top + height]
}

/// The last price beside a closed gutter: a chip in the time row, where it covers
/// no candle, just left of the pane's corner button.
#[derive(Debug, Clone, PartialEq)]
pub struct RowChip {
    /// `[left, top, right, bottom]`.
    pub bounds: [f32; 4],
    pub prims: Vec<ScenePrim>,
}

impl RowChip {
    /// Lay `price` and the bar's progress out in the time `row` of a pane, whose
    /// edge its right one is, `fill` under `ink`, `scale` device pixels to a point.
    /// A row too narrow drops the progress, then the chip.
    #[must_use]
    pub fn in_row(
        row: FlowRect,
        (price, progress): (String, Option<String>),
        [fill, ink]: [PremultipliedRgba; 2],
        scale: f32,
        measure: &dyn TextMeasure,
    ) -> Option<Self> {
        let right = ((row.right - ROW_CHIP_EDGE_PX) * scale).round() / scale;
        // One size, the time labels' own: two sizes on one line round to two feet.
        let size = TIME_LABEL_FONT_PX;
        let sized = |text: String| {
            let width = measure.measure(&text, FontRole::ChartAxis, size)[0];
            (text, width)
        };
        let price = sized(price);
        let least = 2.0 * TAG_PAD_X_PX + price.1;
        let room = right - row.left;
        let progress =
            (progress.map(sized)).filter(|(_, width)| least + ROW_CHIP_GAP_PX + width <= room);
        let width = least + (progress.as_ref()).map_or(0.0, |(_, w)| w + ROW_CHIP_GAP_PX);
        if width > room {
            return None;
        }
        let left = ((right - width) * scale).floor() / scale;
        let [top, bottom] = row_plate([row.top, row.bottom], scale).map(|at| at / scale);
        let bounds = [left, top, right, bottom];
        let ink = Ink::Rgba(ink);
        let y = f32::midpoint(row.top, row.bottom);
        let run = |x: f32, align, (text, _): (String, f32)| {
            ScenePrim::Text(TextRun {
                at: [x, y],
                text,
                ink,
                align,
                font: FontRole::ChartAxis,
                size,
            })
        };
        let mut prims = vec![
            ScenePrim::Rect(bounds, TAG_ROUNDING, Ink::Rgba(fill)),
            run(left + TAG_PAD_X_PX, Align::Left, price),
        ];
        prims.extend(progress.map(|line| run(right - TAG_PAD_X_PX, Align::Right, line)));
        Some(Self { bounds, prims })
    }

    /// `strip`, a part of the time row, as far as `chip` leaves it to others.
    #[must_use]
    pub fn beside(chip: Option<&Self>, strip: FlowRect) -> FlowRect {
        let Some(chip) = chip else { return strip };
        let free = (chip.bounds[0] - TAG_PAD_X_PX).max(strip.left);
        strip.with_right(strip.right.min(free))
    }

    /// The width a time label stands aside for.
    #[must_use]
    pub fn claim(&self) -> TimeChip {
        let [left, _, right, _] = self.bounds;
        TimeChip {
            centre: f32::midpoint(left, right),
            width: right - left,
        }
    }
}

/// How long a price text one gutter is cut for. It grows when a longer one is
/// on the axis and starts over only with another market or other decimals, so
/// neither a trade, a zoom nor a rebuild of the same market takes width back.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GutterFit {
    /// The longest text held, in glyphs; `None` until the axis shows a price.
    glyphs: Option<usize>,
    /// The decimals `glyphs` was read in.
    decimals: u32,
    /// The longest text of the tags whose prices are not the axis's own.
    tags: usize,
    /// The market `glyphs` belongs to, as its host names it.
    market: Option<u64>,
    /// The series started over since the host last named the market.
    rebuilt: bool,
    /// Another market came: its prices are read afresh.
    stale: bool,
    /// The width the host last drew the gutter at.
    drawn: Option<f32>,
    moves_in: Option<f64>,
    /// Closed by the trader: a strip with no text, its tags inside the plot.
    closed: bool,
    /// The width the open gutter would have, which its tags take in the plot.
    inside: Option<f32>,
}

impl GutterFit {
    /// The gutter's width in `metrics`: its text's, or while it has none the
    /// theme's column. Over indicator panes, whose value labels stand in the
    /// same column, never narrower than those need.
    pub(crate) fn width(&self, metrics: &AxisMetrics, over_panes: bool) -> f32 {
        if self.closed {
            return CLOSED_GUTTER_PX;
        }
        self.open_width(metrics, over_panes)
    }

    fn open_width(&self, metrics: &AxisMetrics, over_panes: bool) -> f32 {
        if let Some(fixed) = metrics.fixed_gutter {
            return fixed;
        }
        let fitted = (self.glyphs).map_or(metrics.gutter, |glyphs| metrics.price_gutter(glyphs));
        let floor = if over_panes { metrics.gutter } else { 0.0 };
        fitted.max(floor)
    }

    /// The first `price` of a gutter that has shown none: cut before its first
    /// candles are laid out, so an opening chart never jumps on its second frame.
    pub(crate) fn open(&mut self, price: f64, decimals: u32) {
        if self.glyphs.is_none() {
            self.glyphs = Some(price_text(price, decimals).len().max(self.tags));
            self.decimals = decimals;
        }
    }

    /// Read the `prices` this frame's axis writes in `decimals`. The gutter
    /// takes another width from the next frame, and stands while the trader is
    /// `busy` on the pane, whose plot would change size under the hand.
    pub(crate) fn show(&mut self, prices: [f64; 3], decimals: u32, busy: bool) {
        let longest = prices.map(|price| price_text(price, decimals).len());
        let longest = longest.into_iter().chain([self.tags]).max();
        let afresh = self.stale || self.decimals != decimals;
        let next = longest.max(self.glyphs.filter(|_| !afresh));
        let moves = next != self.glyphs;
        self.moves_in = moves.then_some(if busy { FOLLOW_QUIET_SECONDS } else { 0.0 });
        if !busy {
            (self.glyphs, self.decimals, self.stale) = (next, decimals, false);
        }
    }

    /// Hold room for tags `glyphs` long, from the next prices read.
    pub(crate) fn hold_tags(&mut self, glyphs: usize) {
        self.tags = glyphs;
    }

    /// The series starts over, on this market or on the one named next.
    pub(crate) fn rebuild(&mut self) {
        self.rebuilt = true;
    }

    /// Name the market shown. Another one counts once the series started over:
    /// until then the old market's prices are still on the axis. The width
    /// stands until the new prices come.
    pub(crate) fn on_market(&mut self, market: u64) {
        let rebuilt = std::mem::take(&mut self.rebuilt);
        if self.market.is_none() || (rebuilt && self.market != Some(market)) {
            self.stale = self.market.is_some();
            self.market = Some(market);
        }
    }

    /// Take the width the host drew this gutter at.
    pub(crate) fn draw_at(&mut self, width: f32) {
        self.drawn = Some(width);
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.closed
    }

    /// Open or close the gutter; answers whether that moved it. The width it was
    /// drawn at is no longer its own then.
    pub(crate) fn set_open(&mut self, open: bool) -> bool {
        let moved = self.closed == open;
        if moved {
            (self.closed, self.drawn) = (!open, None);
        }
        moved
    }

    /// Measure in `metrics` the width a closed gutter's tags take in the plot.
    pub(crate) fn measure_inside(&mut self, metrics: &AxisMetrics) {
        self.inside = Some(self.open_width(metrics, false));
    }

    /// The width a tag's text has inside the gutter as drawn, unbounded
    /// before it was; closed, minus the width the tags take in the plot
    /// ([`PriceScale::inside_tags`]).
    pub(crate) fn tag_room(&self) -> f32 {
        if self.closed {
            return -(self.inside).unwrap_or_else(|| AxisMetrics::default().gutter);
        }
        (self.drawn).map_or(f32::INFINITY, |width| (width - TAG_CLEAR_PX).max(0.0))
    }

    /// Seconds until the host should draw the width the last prices asked
    /// for, `None` when the gutter already stands at it.
    pub(crate) fn moves_in(&self) -> Option<f64> {
        self.moves_in
    }
}

/// Whether a gridline label centred at `at` would share pixels with a chip
/// already written on this axis, and should therefore stand aside.
///
/// `label` and `chip` are the two extents along the axis (heights on the price
/// axis, widths on the time strip), asked for separately because the time
/// strip drops its labels to `HH:MM` while the pointer's chip stays `HH:MM:SS`.
/// Two boxes touch once their centres are within half of each extent, plus
/// the padding a chip wears over its text.
///
/// Each claim is the coordinate the chip will *actually* be drawn at, not the
/// pointer's, which the time strip clamps away from near its edges.
#[must_use]
pub fn claimed(at: f32, label: f32, chip: f32, claims: impl IntoIterator<Item = f32>) -> bool {
    let clearance = (label + chip) / 2.0 + TAG_PAD_X_PX;
    claims
        .into_iter()
        .any(|claim| (claim - at).abs() < clearance)
}

/// How a price is written on the price axis, wherever it is written, in the
/// `decimals` of the [`PriceScale`](crate::geometry::PriceScale) it stands on.
///
/// One owner for every mark that shares a gutter — the round-number labels,
/// the last-price chip, the crosshair's tag, the compass's, and the level a
/// drawing declares — so one price is never spelled two ways an inch apart.
#[must_use]
pub fn price_text(price: f64, decimals: u32) -> String {
    // A feed names the decimals; past what a price can hold they are padding.
    let places = decimals.min(Decimal::MAX_SCALE) as usize;
    format!("{price:.places$}")
}

/// The pointer's time chip on the time strip: where it is centred and how
/// wide its text is, as the host laid it out this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeChip {
    pub centre: f32,
    pub width: f32,
}

/// Whether a strip label `label` wide centred at `at` would share pixels with
/// the pointer's chip, when there is one. The one width both the day
/// separator and the time labels stand aside for: the chip's real text.
#[must_use]
pub fn time_claimed(chip: Option<TimeChip>, at: f32, label: f32) -> bool {
    chip.is_some_and(|chip| claimed(at, label, chip.width, [chip.centre]))
}

/// The row a price tag `height` tall in all, its price's row `label` of it,
/// stands on for a price at `y`: that price's own, or higher where the tag would
/// hang past `foot`, the last row of the plot it belongs to.
#[must_use]
pub fn tag_row(y: f32, label: f32, height: f32, foot: f32) -> f32 {
    y.min(foot - (height - label / 2.0))
}

/// The rows a price tag at `y` takes on the axis of a plot ending at `foot`, as
/// `label`-sized claims: its price, and `second` below it the line it carries, if
/// any, which covers the chip's grown bottom, since a label stands aside within a
/// label.
pub fn price_tag_claims(
    y: f32,
    label: f32,
    second: Option<f32>,
    foot: f32,
) -> impl Iterator<Item = f32> {
    let y = tag_row(y, label, label + second.unwrap_or(0.0) + TAG_PAD_Y_PX, foot);
    std::iter::once(y).chain(second.map(|height| y + height))
}

/// The size a tag's second line is set at: [`SECOND_LINE_PX`], smaller in
/// proportion when `width_at_full`, its text measured at that size, would run
/// past the `room` its gutter has — never below [`SECOND_LINE_MIN_PX`].
#[must_use]
pub fn second_line_font_px(width_at_full: f32, room: f32) -> f32 {
    if width_at_full <= room {
        return SECOND_LINE_PX;
    }
    // Half points, cut down: a monospace line scales with its size, and the
    // glyphs' pixel rounding must not push it back over.
    let fitted = (SECOND_LINE_PX * room / width_at_full * 2.0).floor() / 2.0;
    fitted.max(SECOND_LINE_MIN_PX)
}

#[cfg(test)]
#[path = "price_tag_tests.rs"]
mod price_tag_tests;

#[cfg(test)]
#[path = "last_price_tests.rs"]
mod last_price_tests;
