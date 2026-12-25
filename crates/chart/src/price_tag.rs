//! The chips written on the chart's axes, as numbers: where one claims the
//! axis so a gridline label stands aside, how wide a price gutter its texts
//! ask for, and the size a price tag's second line is set at so the chip stays
//! inside it. The host lays the text out and paints; nothing here measures a
//! glyph.
use crate::constants::{AXIS_LABEL_FONT_PX, AXIS_LABEL_GAP_PX, FOLLOW_QUIET_SECONDS};
use crate::style::CandleStyle;
use quantick_appearance::{AxisMetrics, ResolvedTheme, Token};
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
}

impl GutterFit {
    /// The gutter's width in `metrics`: its text's, or while it has none the
    /// theme's column. Over indicator panes, whose value labels stand in the
    /// same column, never narrower than those need.
    pub(crate) fn width(&self, metrics: &AxisMetrics, over_panes: bool) -> f32 {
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

    /// The width a tag's text has inside the gutter as drawn, unbounded
    /// before it was.
    pub(crate) fn tag_room(&self) -> f32 {
        self.drawn
            .map_or(f32::INFINITY, |width| width - TAG_CLEAR_PX)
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

/// The rows a price tag at `y` takes on the axis, as label-sized claims: its
/// price, and `second_line` below it the line it carries, if any — which
/// covers the chip's grown bottom, since a label stands aside within a label.
pub fn price_tag_claims(y: f32, second_line: Option<f32>) -> impl Iterator<Item = f32> {
    std::iter::once(y).chain(second_line.map(|height| y + height))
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
