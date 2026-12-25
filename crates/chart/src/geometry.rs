//! Pure chart geometry: mapping bars to pixel positions.
//!
//! No dependency on egui, so the coordinate math (price to y, bar index to x,
//! auto-scaling) is unit-testable without a display. Prices are `Decimal` in
//! the engine and become `f64` here, at the display boundary, where
//! determinism no longer applies.

use quantick_engine::Bar;
use rust_decimal::prelude::ToPrimitive as _;

pub use crate::constants::{
    AUTO_PAD_FRAC, AXIS_LABEL_FONT_PX, AXIS_LABEL_GAP_PX, TIME_LABEL_FONT_PX,
};
use crate::constants::{
    AXIS_LABEL_MIN_GAP_PX, AXIS_LABEL_SPACING_PX, AXIS_MAX_DECIMALS, AXIS_MAX_TICKS,
    AXIS_MIN_TICKS, AXIS_STEP_EPSILON, COMPACT_VALUE_DECIMALS, FALLBACK_BODY_HEIGHT,
    FALLBACK_HALF_WIDTH, MAX_TAPE_PADDING_SHARE, SAFE_PIXEL_LIMIT, TAPE_AXIS_REFIT_SPAN_RATIO,
    TIME_LABEL_MIN_GAP_PX, TIME_LABEL_SPACING_PX,
};

/// A `Decimal` price as an `f64` for pixel math (display only).
#[must_use]
pub fn to_f64(price: rust_decimal::Decimal) -> f64 {
    price.to_f64().unwrap_or(0.0)
}

/// The renderer's `lerp` across `[from, to]`.
pub(crate) fn lerp(from: f32, to: f32, t: f32) -> f32 {
    (1.0 - t) * from + t * to
}

/// Vertical price → y-pixel mapping, auto-scaled to a price range.
///
/// `hi` maps to `top` (screen y grows downward) and `lo` to `bottom`, unless the
/// scale is [inverted](Self::with_inverted); every layer reading it turns over together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceScale {
    lo: f64,
    hi: f64,
    top: f32,
    bottom: f32,
    inverted: bool,
    decimals: u32,
    tag_room: f32,
}

impl PriceScale {
    /// Auto-scale to the high/low range of `bars` (and the forming `partial`),
    /// padded by `pad_frac` of the range on each side. `None` if there is nothing to scale.
    #[must_use]
    pub fn auto<'a>(
        bars: impl IntoIterator<Item = &'a Bar>,
        partial: Option<&'a Bar>,
        top: f32,
        bottom: f32,
        pad_frac: f64,
    ) -> Option<Self> {
        Self::auto_including(bars, partial, None, top, bottom, pad_frac)
    }

    /// [`Self::auto`] over the bars and, when there are bars at all, the
    /// `(lo, hi)` price range `also` covers too.
    #[must_use]
    pub fn auto_including<'a>(
        bars: impl IntoIterator<Item = &'a Bar>,
        partial: Option<&'a Bar>,
        also: Option<(f64, f64)>,
        top: f32,
        bottom: f32,
        pad_frac: f64,
    ) -> Option<Self> {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for bar in bars.into_iter().chain(partial) {
            lo = lo.min(to_f64(bar.low));
            hi = hi.max(to_f64(bar.high));
        }
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        if let Some((also_lo, also_hi)) =
            also.filter(|(also_lo, also_hi)| also_lo.is_finite() && also_hi.is_finite())
        {
            lo = lo.min(also_lo);
            hi = hi.max(also_hi);
        }
        // Pad; guarantee a non-zero span even when hi == lo (a flat range).
        let span = (hi - lo).max(f64::EPSILON);
        let pad = span * pad_frac;
        Some(Self {
            lo: lo - pad,
            hi: hi + pad,
            top,
            bottom,
            inverted: false,
            decimals: 0,
            tag_room: f32::INFINITY,
        })
    }

    /// A scale over an explicit `[lo, hi]` price range mapped to `[top, bottom]`
    /// pixels, for a price axis under manual pan/zoom.
    #[must_use]
    pub fn from_range(lo: f64, hi: f64, top: f32, bottom: f32) -> Self {
        // Guard against a reversed or zero span.
        let (lo, hi) = if hi > lo {
            (lo, hi)
        } else {
            (lo - 0.5, lo + 0.5)
        };
        Self {
            lo,
            hi,
            top,
            bottom,
            inverted: false,
            decimals: 0,
            tag_room: f32::INFINITY,
        }
    }

    /// The same scale turned upside down when `inverted`: `lo` maps to `top`
    /// and `hi` to `bottom`; `(lo, hi)` stay ordered as prices.
    #[must_use]
    pub fn with_inverted(mut self, inverted: bool) -> Self {
        self.inverted = inverted;
        self
    }

    #[must_use]
    pub fn is_inverted(&self) -> bool {
        self.inverted
    }

    /// The same scale, writing its prices in `decimals`; whole numbers until told.
    #[must_use]
    pub fn with_decimals(mut self, decimals: u32) -> Self {
        self.decimals = decimals;
        self
    }

    /// The decimals a price is written in on this scale's axis.
    #[must_use]
    pub fn decimals(&self) -> u32 {
        self.decimals
    }

    /// The same scale, beside a gutter whose tags have `room` for their text;
    /// any width fits until told.
    #[must_use]
    pub(crate) fn with_tag_room(mut self, room: f32) -> Self {
        self.tag_room = room;
        self
    }

    /// The width a tag's text has inside this scale's gutter.
    #[must_use]
    pub(crate) fn tag_room(&self) -> f32 {
        self.tag_room
    }

    /// Pixels per unit of price, positive either way up. Never derive it from two
    /// `y()` values: at an index-future price f32 resolves only 0.0625 px.
    #[must_use]
    pub fn px_per_price(&self) -> f64 {
        let span = self.hi - self.lo;
        if span.abs() < f64::EPSILON {
            return 0.0;
        }
        f64::from(self.bottom - self.top) / span
    }

    #[must_use]
    pub fn y(&self, price: f64) -> f32 {
        let span = self.hi - self.lo;
        if span.abs() < f64::EPSILON {
            return f32::midpoint(self.top, self.bottom);
        }
        let frac = if self.inverted {
            ((price - self.lo) / span) as f32
        } else {
            ((self.hi - price) / span) as f32
        };
        self.top + frac * (self.bottom - self.top)
    }

    /// The screen band covering the price interval between `a` and `b`
    /// (either order): `(top_y, bottom_y)` with `top_y <= bottom_y`,
    /// whichever way up the scale is.
    /// Hand-rolled `(y(hi), y(lo))` gives a negative, silently dropped rect upside down.
    #[must_use]
    pub fn band(&self, a: f64, b: f64) -> (f32, f32) {
        let ya = self.y(a);
        let yb = self.y(b);
        (ya.min(yb), ya.max(yb))
    }

    /// The price at a given y-pixel — the inverse of [`y`](PriceScale::y), for a
    /// crosshair readout.
    #[must_use]
    pub fn price_at(&self, y: f32) -> f64 {
        let height = self.bottom - self.top;
        if height.abs() < f32::EPSILON {
            return f64::midpoint(self.lo, self.hi);
        }
        let frac = f64::from((y - self.top) / height); // 0 at top, 1 at bottom
        if self.inverted {
            self.lo + frac * (self.hi - self.lo)
        } else {
            self.hi - frac * (self.hi - self.lo)
        }
    }

    /// The padded `(lo, hi)` price range this scale covers.
    #[must_use]
    pub fn range(&self) -> (f64, f64) {
        (self.lo, self.hi)
    }

    /// The pixel rows it maps prices over, top then bottom.
    #[must_use]
    pub fn rows(&self) -> (f32, f32) {
        (self.top, self.bottom)
    }
}

/// The price window to draw a frame with, given what is in view.
///
/// Normally [`PriceScale::auto`] over the visible bars and the `tape` price
/// range, so the live price never leaves the axis. When the view holds none of
/// them, it falls back to `last`, so the axis holds still, then to the newest
/// bar. `None` only when there is no data anywhere.
#[must_use]
pub fn price_window<'a>(
    visible: impl IntoIterator<Item = &'a Bar>,
    visible_partial: Option<&'a Bar>,
    tape: Option<(f64, f64)>,
    last: Option<(f64, f64)>,
    newest: Option<&Bar>,
    top: f32,
    bottom: f32,
) -> Option<PriceScale> {
    PriceScale::auto_including(visible, visible_partial, tape, top, bottom, AUTO_PAD_FRAC)
        .or_else(|| last.map(|(lo, hi)| PriceScale::from_range(lo, hi, top, bottom)))
        .or_else(|| PriceScale::auto(&[], newest, top, bottom, AUTO_PAD_FRAC))
}

/// The price window of a pane that shows only the tape.
///
/// Where the tape's prints traded and the last traded price, padded like
/// [`price_window`]: no bar range enters it, so the axis follows the tape
/// rather than the candles the pane no longer draws, and a last price past
/// the prints still drags the axis with it. With no print on the tape the
/// previous frame's window `last` holds while its radius-safe interior contains
/// the recent prices. It refits after a margin breach or a contraction to half
/// the prior useful span. With no recent prints it holds until the latest
/// price breaches that margin; without a prior window, use the last price alone.
/// `min_padding_px` reserves room for the largest tape dot without moving its
/// centre away from its factual price. Zero keeps the standard five-percent fit.
#[must_use]
pub fn tape_price_window(
    tape: Option<(f64, f64)>,
    last_price: Option<f64>,
    last: Option<(f64, f64)>,
    top: f32,
    bottom: f32,
    min_padding_px: f32,
) -> Option<PriceScale> {
    let height = f64::from((bottom - top).max(0.0));
    let inset = if height > 0.0 && min_padding_px.is_finite() {
        (f64::from(min_padding_px.max(0.0)) / height).min(MAX_TAPE_PADDING_SHARE)
    } else {
        0.0
    };
    let pad_fraction = AUTO_PAD_FRAC.max(inset / (1.0 - 2.0 * inset));
    let safe_range = |(lo, hi): (f64, f64)| {
        let guard = (hi - lo) * inset;
        (lo + guard, hi - guard)
    };
    let last_price = last_price.filter(|price| price.is_finite());
    let Some((low, high)) = tape.filter(|(low, high)| low.is_finite() && high.is_finite()) else {
        return last
            .map(|(lo, hi)| {
                let (safe_lo, safe_hi) = safe_range((lo, hi));
                if let Some(price) = last_price
                    && (price < safe_lo || price > safe_hi)
                {
                    let (lo, hi) = (lo.min(price), hi.max(price));
                    let pad = (hi - lo).max(f64::EPSILON) * pad_fraction;
                    PriceScale::from_range(lo - pad, hi + pad, top, bottom)
                } else {
                    PriceScale::from_range(lo, hi, top, bottom)
                }
            })
            .or_else(|| {
                let price = last_price?;
                Some(PriceScale::from_range(price, price, top, bottom))
            });
    };
    let (mut lo, mut hi) = (low.min(high), low.max(high));
    if let Some(price) = last_price {
        lo = lo.min(price);
        hi = hi.max(price);
    }
    if let Some(previous) = last {
        let (safe_lo, safe_hi) = safe_range(previous);
        if lo >= safe_lo
            && hi <= safe_hi
            && hi - lo > (safe_hi - safe_lo) * TAPE_AXIS_REFIT_SPAN_RATIO
        {
            return Some(PriceScale::from_range(previous.0, previous.1, top, bottom));
        }
    }
    let pad = (hi - lo).max(f64::EPSILON) * pad_fraction;
    Some(PriceScale::from_range(lo - pad, hi + pad, top, bottom))
}

/// An axis-aligned box in pixel coordinates: a candle body, or a pane's
/// measured band. [`candle_geometry`] guarantees finite coordinates,
/// `left <= right` and `top <= bottom`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PixelRect {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl PixelRect {
    #[must_use]
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    #[must_use]
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }
}

/// One vertical wick segment in pixel coordinates, split around the body;
/// [`candle_geometry`] omits a zero-length one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerticalSegment {
    pub x: f32,
    pub top: f32,
    pub bottom: f32,
}

impl VerticalSegment {
    #[must_use]
    pub fn length(self) -> f32 {
        self.bottom - self.top
    }
}

/// Renderer-independent geometry for one candlestick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandleGeometry {
    pub body: PixelRect,
    pub upper_wick: Option<VerticalSegment>,
    pub lower_wick: Option<VerticalSegment>,
}

fn safe_pixel(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-SAFE_PIXEL_LIMIT, SAFE_PIXEL_LIMIT)
    } else {
        fallback
    }
}

fn scale_fallback_y(scale: &PriceScale) -> f32 {
    match (scale.top.is_finite(), scale.bottom.is_finite()) {
        (true, true) => safe_pixel(f32::midpoint(scale.top, scale.bottom), 0.0),
        (true, false) => safe_pixel(scale.top, 0.0),
        (false, true) => safe_pixel(scale.bottom, 0.0),
        (false, false) => 0.0,
    }
}

fn safe_scaled_y(scale: &PriceScale, price: rust_decimal::Decimal) -> f32 {
    safe_pixel(scale.y(to_f64(price)), scale_fallback_y(scale))
}

/// Map one OHLC bar into safe, renderer-independent pixel geometry.
///
/// A sub-pixel body grows symmetrically to `min_body_height`; the wicks end at
/// the body edges, so neither shows through a transparent body. Invalid
/// dimensions receive visible finite fallbacks.
#[must_use]
pub fn candle_geometry(
    scale: &PriceScale,
    bar: &Bar,
    xc: f32,
    half_width: f32,
    min_body_height: f32,
) -> CandleGeometry {
    let xc = safe_pixel(xc, 0.0);
    let half_width = if half_width.is_finite() {
        half_width
            .abs()
            .clamp(FALLBACK_HALF_WIDTH, SAFE_PIXEL_LIMIT)
    } else {
        FALLBACK_HALF_WIDTH
    };
    let min_body_height = if min_body_height.is_finite() && min_body_height >= 0.0 {
        min_body_height.min(SAFE_PIXEL_LIMIT)
    } else {
        FALLBACK_BODY_HEIGHT
    };

    let y_open = safe_scaled_y(scale, bar.open);
    let y_close = safe_scaled_y(scale, bar.close);
    let raw_top = y_open.min(y_close);
    let raw_bottom = y_open.max(y_close);
    let raw_height = raw_bottom - raw_top;
    let (body_top, body_bottom) = if raw_height < min_body_height {
        let center = f32::midpoint(raw_top, raw_bottom);
        let half_height = min_body_height / 2.0;
        (center - half_height, center + half_height)
    } else {
        (raw_top, raw_bottom)
    };

    let body = PixelRect {
        left: xc - half_width,
        right: xc + half_width,
        top: body_top,
        bottom: body_bottom,
    };

    let high_y = safe_scaled_y(scale, bar.high);
    let low_y = safe_scaled_y(scale, bar.low);
    // Screen-space extremes rather than the price names: on an inverted scale
    // the high's pixel sits *below* the body, and reading "upper" from
    // `bar.high` alone would drop both wicks.
    let wick_top = high_y.min(low_y);
    let wick_bottom = high_y.max(low_y);
    let upper_top = wick_top.min(body.top);
    let lower_bottom = wick_bottom.max(body.bottom);
    let upper_wick = (upper_top < body.top).then_some(VerticalSegment {
        x: xc,
        top: upper_top,
        bottom: body.top,
    });
    let lower_wick = (lower_bottom > body.bottom).then_some(VerticalSegment {
        x: xc,
        top: body.bottom,
        bottom: lower_bottom,
    });

    CandleGeometry {
        body,
        upper_wick,
        lower_wick,
    }
}

/// Round "nice" price ticks spanning `[lo, hi]`, aiming for about `target`
/// labels, by Heckbert's nice numbers (100, 102.5, 105, not 100.37).
#[must_use]
pub fn nice_ticks(lo: f64, hi: f64, target: usize) -> Vec<f64> {
    if hi <= lo || target == 0 {
        return Vec::new();
    }
    let step = nice_num(nice_num(hi - lo, false) / target as f64, true);
    if step <= 0.0 || !step.is_finite() {
        return Vec::new();
    }
    let first = (lo / step).ceil() * step;
    let mut ticks = Vec::new();
    let mut v = first;
    // Guard the loop count in case of pathological inputs.
    for _ in 0..(target * 4 + 8) {
        if v > hi + step * 0.001 {
            break;
        }
        if v >= lo - step * 0.001 {
            ticks.push(v);
        }
        v += step;
    }
    ticks
}

/// Thresholds a tick label is abbreviated at, largest first, with the suffix
/// that replaces the zeros. Below the smallest the value is printed as it is.
/// Same spellings as the aggression bubbles' own `format_quantity`.
const AXIS_UNITS: [(f64, &str); 3] = [(1e9, "B"), (1e6, "M"), (1e3, "K")];

/// How a time label is written, longest first.
///
/// Seconds are dropped, never labels, to keep the axis a scale on a narrow strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeLabelFormat {
    /// `HH:MM:SS` — the full instant.
    Full,
    /// `HH:MM` — seconds dropped.
    Short,
}

impl TimeLabelFormat {
    /// Longest first: the axis takes the first one that fits.
    pub const ALL: [Self; 2] = [Self::Full, Self::Short];

    /// A representative string of this format's exact width. Monospace, so
    /// every instant measures the same: one measurement answers for every label.
    #[must_use]
    pub fn sample(self) -> &'static str {
        match self {
            Self::Full => "00:00:00",
            Self::Short => "00:00",
        }
    }

    fn precision(self) -> quantick_engine::civil::ClockPrecision {
        match self {
            Self::Full => quantick_engine::civil::ClockPrecision::Second,
            Self::Short => quantick_engine::civil::ClockPrecision::Minute,
        }
    }
}

/// An instant written in a chosen [`TimeLabelFormat`] in the display
/// timezone `tz`: what the time axis and the day separator both call.
#[must_use]
pub fn time_label(
    ms: i64,
    tz: quantick_engine::civil::TzOffset,
    format: TimeLabelFormat,
) -> String {
    quantick_engine::civil::fmt_clock(ms, tz, format.precision())
}

/// Bar slots to advance between two time labels so that neighbours can never
/// touch, given how wide one candle and one label are on screen.
/// At least 1: a stride of zero would be an infinite loop.
#[must_use]
pub fn time_label_stride(candle_width_px: f32, label_width_px: f32) -> usize {
    if !candle_width_px.is_finite() || candle_width_px <= 0.0 {
        return 1;
    }
    let label = if label_width_px.is_finite() {
        label_width_px.max(0.0)
    } else {
        0.0
    };
    // Whichever is further apart: comfortable, or far enough not to collide.
    let needed = (label + TIME_LABEL_MIN_GAP_PX).max(TIME_LABEL_SPACING_PX);
    let stride = (needed / candle_width_px).ceil();
    if stride.is_finite() && stride >= 1.0 {
        // Saturating keeps a strip narrower than one label a very large stride,
        // not an undefined cast.
        stride as usize
    } else {
        1
    }
}

/// Whether a label of this width, centred at `x`, fits wholly inside
/// `[left, right]`.
#[must_use]
pub fn label_fits(x: f32, label_width_px: f32, left: f32, right: f32) -> bool {
    let half = label_width_px / 2.0;
    x - half >= left && x + half <= right
}

/// Where a chip `width_px` wide (its padding included) centres on a strip
/// from `left` to `right` when it follows `at`: as near `at` as the strip
/// lets it stay whole; on a strip narrower than the chip, flush with the left
/// edge, the caller clipping the rest at `right`.
#[must_use]
pub fn chip_centre(at: f32, width_px: f32, left: f32, right: f32) -> f32 {
    let half = width_px / 2.0;
    if right - left <= width_px {
        return left + half;
    }
    at.clamp(left + half, right - half)
}

/// One value for a compact readout (the indicator legend's last-value cell):
/// the axis units' own spellings — `1.20M`, `3.40K` — so the legend and the
/// axis beside it can never write a thousand two ways. Non-finite values are
/// an honest `—`, never a `NaN` on screen.
#[must_use]
pub fn compact_value(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let (unit, suffix) = AXIS_UNITS
        .into_iter()
        .find(|(threshold, _)| value.abs() >= *threshold)
        .unwrap_or((1.0, ""));
    format!("{:.COMPACT_VALUE_DECIMALS$}{suffix}", value / unit)
}

/// Labelled ticks for a vertical axis `height_px` tall spanning `[lo, hi]`:
/// round numbers written against their step and magnitude, so a CVD in the
/// millions reads `1.2M` while an oscillator reads `70`.
/// Every label shares one unit: a column mixing `900` and `1.1k` reads twice.
/// The height decides both how many labels are asked for and how many fit.
#[must_use]
pub fn axis_labels(lo: f64, hi: f64, height_px: f32) -> Vec<(f64, String)> {
    let ticks = thin_to_fit(
        nice_ticks(lo, hi, tick_target(height_px)),
        hi - lo,
        height_px,
    );
    let step = match ticks.as_slice() {
        [first, second, ..] => second - first,
        _ => hi - lo,
    };
    let largest = ticks.iter().fold(0.0_f64, |acc, tick| acc.max(tick.abs()));
    let (unit, suffix) = AXIS_UNITS
        .into_iter()
        .find(|(threshold, _)| largest >= *threshold)
        .unwrap_or((1.0, ""));
    let decimals = tick_decimals(step / unit);
    ticks
        .into_iter()
        .map(|tick| {
            // Zero is zero in every unit; "0.0M" is three characters of noise
            // on the one label a flow pane is read against.
            let label = if is_zero_tick(tick, step) {
                "0".to_owned()
            } else {
                format!("{:.*}{suffix}", decimals, tick / unit)
            };
            (tick, label)
        })
        .collect()
}

/// Whether `tick` is the sequence's zero, within a rounding error of `step`:
/// [`nice_ticks`] adds `step`, so an inexact one lands on `-2.8e-17`, which
/// would print `-0.0` and hide zero from the thinning anchor.
fn is_zero_tick(tick: f64, step: f64) -> bool {
    tick.abs() <= step.abs() * AXIS_STEP_EPSILON
}

fn tick_target(height_px: f32) -> usize {
    let by_room = if height_px.is_finite() && height_px > 0.0 {
        (height_px / AXIS_LABEL_SPACING_PX) as usize
    } else {
        0
    };
    by_room.clamp(AXIS_MIN_TICKS, AXIS_MAX_TICKS)
}

/// Keep every `stride`-th label until the column clears
/// [`AXIS_LABEL_MIN_GAP_PX`], anchored on zero when zero is one of them: it
/// is the line a flow pane is read against.
/// What survives is still round: keeping every other tick only multiplies the step.
fn thin_to_fit(ticks: Vec<f64>, span: f64, height_px: f32) -> Vec<f64> {
    let [first, second, ..] = ticks.as_slice() else {
        return ticks;
    };
    let step = second - first;
    let gap_px = f64::from(height_px) * (step / span);
    if !gap_px.is_finite() || gap_px <= 0.0 || gap_px >= f64::from(AXIS_LABEL_MIN_GAP_PX) {
        return ticks;
    }
    let stride = (f64::from(AXIS_LABEL_MIN_GAP_PX) / gap_px).ceil() as usize;
    let anchor = ticks
        .iter()
        .position(|tick| is_zero_tick(*tick, step))
        .unwrap_or(0);
    ticks
        .into_iter()
        .enumerate()
        .filter(|(index, _)| index % stride == anchor % stride)
        .map(|(_, tick)| tick)
        .collect()
}

/// Decimals that keep two neighbouring labels apart when they advance by
/// `step`: a step of 250 needs none, 2.5k needs one, 0.05 needs two.
/// The fewest that write `step` back exactly, so no label rounds into its neighbour.
fn tick_decimals(step: f64) -> usize {
    if !step.is_finite() || step <= 0.0 {
        return 0;
    }
    (0..AXIS_MAX_DECIMALS)
        .find(|decimals| {
            let factor = 10f64.powi(i32::try_from(*decimals).unwrap_or(0));
            ((step * factor).round() / factor - step).abs() <= step * AXIS_STEP_EPSILON
        })
        .unwrap_or(AXIS_MAX_DECIMALS)
}

/// A "nice" number near `range`: 1, 2, 5 or 10 × a power of ten. When `round`,
/// picks the nearest nice value; otherwise the smallest nice value ≥ `range`.
fn nice_num(range: f64, round: bool) -> f64 {
    if range <= 0.0 || !range.is_finite() {
        return 0.0;
    }
    let exp = range.log10().floor();
    let frac = range / 10f64.powf(exp);
    let nice = if round {
        if frac < 1.5 {
            1.0
        } else if frac < 3.0 {
            2.0
        } else if frac < 7.0 {
            5.0
        } else {
            10.0
        }
    } else if frac <= 1.0 {
        1.0
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * 10f64.powf(exp)
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod geometry_tests;
