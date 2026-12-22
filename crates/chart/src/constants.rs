//! Tunable paddings, label spacings, strip sizes, flip thresholds and
//! display cutoffs of the crate-root chart modules. One place for later
//! config wiring; `flow_execution/constants.rs` holds regional FLOW's own.

// Price axis fit (`geometry.rs`).

/// Fraction of the price span padded above and below the candles.
pub const AUTO_PAD_FRAC: f64 = 0.05;

/// Keep a positive price span between the two decorated tape edges.
pub(crate) const MAX_TAPE_PADDING_SHARE: f64 = 0.45;

/// Share of the held tape axis's useful span the recent prices must fill for
/// the axis to hold; at or below it the axis refits.
pub(crate) const TAPE_AXIS_REFIT_SPAN_RATIO: f64 = 0.5;

// Candle geometry guards (`geometry.rs`).

// Constraining intermediates keeps additions and subtractions finite even for
// hostile inputs close to `f32::MAX`.
pub(crate) const SAFE_PIXEL_LIMIT: f32 = f32::MAX / 8.0;

/// Candle half width, in pixels, when the computed one is not finite.
pub(crate) const FALLBACK_HALF_WIDTH: f32 = 0.5;

/// Candle body height, in pixels, when the computed one is not finite.
pub(crate) const FALLBACK_BODY_HEIGHT: f32 = 1.0;

// Price and time axis labels (`geometry.rs`).

/// Pixels of axis height per label *asked for*.
///
/// [`nice_ticks`](crate::geometry::nice_ticks) can hand back half or double the ask,
/// so an axis asks generously and thins to fit ([`AXIS_LABEL_MIN_GAP_PX`]).
pub(crate) const AXIS_LABEL_SPACING_PX: f32 = 20.0;

/// Fewest labels an axis asks for: below two there is no scale to read.
pub(crate) const AXIS_MIN_TICKS: usize = 2;

/// Most labels an axis asks for, however tall it grows.
pub(crate) const AXIS_MAX_TICKS: usize = 8;

/// Least vertical room between two labels, in pixels; the axis drops every
/// other label until it clears.
pub(crate) const AXIS_LABEL_MIN_GAP_PX: f32 = 18.0;

/// Least horizontal room between two time labels, in pixels.
///
/// Smaller than [`AXIS_LABEL_MIN_GAP_PX`]: a time label is read as one word.
pub(crate) const TIME_LABEL_MIN_GAP_PX: f32 = 12.0;

/// Comfortable distance between two time labels, in pixels.
///
/// A floor on the spacing, never a cap.
pub(crate) const TIME_LABEL_SPACING_PX: f32 = 110.0;

/// Time label font size, in pixels.
pub const TIME_LABEL_FONT_PX: f32 = 10.0;

/// Gap between the axis rule and a tick label, in pixels. Shared by the price
/// gutter and every pane's, so the numbers form one column down the chart.
pub const AXIS_LABEL_GAP_PX: f32 = 6.0;

/// Width of the right-hand price gutter, in pixels.
pub const PRICE_GUTTER_PX: f32 = 64.0;

/// Tick label font size, in pixels. Shared for the same reason.
pub const AXIS_LABEL_FONT_PX: f32 = 11.0;

/// Most decimals a tick label ever shows.
pub(crate) const AXIS_MAX_DECIMALS: usize = 4;

/// Relative tolerance for "this many decimals writes the step back exactly".
/// Steps are 1/2/5 times a power of ten, so the only error is binary floating point's.
pub(crate) const AXIS_STEP_EPSILON: f64 = 1e-6;

/// Decimals a compact readout shows below the smallest abbreviation unit.
pub(crate) const COMPACT_VALUE_DECIMALS: usize = 2;

// Live strip (`live_strip.rs`).

/// Width of the strip, in pixels.
pub const LIVE_STRIP_WIDTH_PX: f32 = 84.0;

/// Stroke of the best bid/ask touch markers, in pixels.
pub const TOUCH_MARKER_STROKE_PX: f32 = 1.5;

/// Alpha of the strip's left border line, against the chart body.
pub const STRIP_BORDER_ALPHA: f32 = 0.3;

/// Left inset of the strip's content, in pixels, so the border stays visible.
pub const STRIP_ROW_INSET_PX: f32 = 1.0;

/// Opacity of the histogram bars.
pub const HISTOGRAM_ALPHA: f32 = 0.8;

/// Widest histogram bar, as a fraction of the strip's half width.
pub const HISTOGRAM_MAX_HALF_FRAC: f32 = 0.94;

// Price view flip (`price_view.rs`).

/// How many auto-fit spans wide a drag may stretch the price window before it
/// flips the chart instead (bars flat to the eye at 40x). The wheel never flips.
pub const FLIP_SPAN_FACTOR: f64 = 40.0;

/// How far back inside [`FLIP_SPAN_FACTOR`] the span must contract before the
/// drag may flip again.
/// Without this band a hand tremor at the threshold would strobe the orientation.
pub const FLIP_REARM_FRACTION: f64 = 0.95;

// Live price follow (`price_follow.rs`). Fractions are of the half span.

/// The strip along the top and bottom edge, 5% of the height, the last price
/// is slid out of; anywhere else it moves nothing.
pub(crate) const FOLLOW_EDGE: f64 = 0.1;

/// The strip's least height in points: the price tag and the newest bubble
/// fit in it uncut.
pub(crate) const FOLLOW_EDGE_MIN_PT: f64 = 24.0;

/// The strip's most, on a pane too short for [`FOLLOW_EDGE_MIN_PT`].
pub(crate) const FOLLOW_EDGE_MAX: f64 = 0.5;

/// How deep in the strip the price starts a slide: a price that trembles on
/// the strip's own edge does not.
pub(crate) const FOLLOW_START: f64 = 0.01;

/// The speed, in half spans a second, at which a slide is over.
pub(crate) const FOLLOW_SETTLED: f64 = 0.02;

/// The slide's pull, per second: soft at both ends, 90% of the way in 0.55 s.
pub(crate) const FOLLOW_PULL: f64 = 7.0;

/// How many times harder it pulls as the price reaches the pane's edge.
pub(crate) const FOLLOW_URGENCY: f64 = 10.0;

/// Share of the strip, along the edge itself, a burst never takes the price
/// into.
pub(crate) const FOLLOW_GUARD: f64 = 0.15;

/// How long after the trader's last act the view keeps still.
pub const FOLLOW_QUIET_SECONDS: f64 = 3.0;

/// The most time one frame may move by, so a stalled frame does not leap.
pub(crate) const FOLLOW_MAX_STEP_SECONDS: f64 = 0.05;

/// The same for the frame that starts a slide: one frame at 60 Hz.
pub(crate) const FOLLOW_FIRST_STEP_SECONDS: f64 = 1.0 / 60.0;

// The held auto-fit (`price_view.rs`).

/// A chart with fewer bars is still opening: its fit grows with them.
pub(crate) const FIT_OPENING_BARS: usize = 30;

/// Time constant of that growth, and the share of the span that ends it.
pub(crate) const FIT_GROW_SECONDS: f64 = 0.2;
pub(crate) const FIT_GROWN: f64 = 0.001;

// Footprint projection (`footprint_projection.rs`).

/// How many of the newest *closed* bars feed the adaptive imbalance floor.
pub const ADAPTIVE_FLOOR_BARS: usize = 50;

/// Percentile of per-row volume, over [`ADAPTIVE_FLOOR_BARS`], that sets the
/// adaptive imbalance floor.
pub(crate) const ADAPTIVE_FLOOR_PERCENTILE: usize = 60;

/// Least magnitude a footprint quantity is written in millions: the value
/// that rounds to `1000.0k` at one decimal rolls to `1.0M` instead.
pub(crate) const QTY_MILLIONS_FROM: f64 = 999_950.0;

/// Least magnitude a footprint quantity is written in thousands, for the same
/// rounding reason as [`QTY_MILLIONS_FROM`].
pub(crate) const QTY_THOUSANDS_FROM: f64 = 999.95;

/// Least magnitude a footprint quantity is written without decimals.
pub(crate) const QTY_WHOLE_FROM: f64 = 100.0;

// Footprint level of detail (`footprint_lod.rs`).

/// Smallest font the ladder draws its quantities at, in pixels; every text
/// floor below is measured from it.
pub const LADDER_MIN_FONT_PX: f32 = 7.0;

/// Advance width of a monospace glyph, as a fraction of the font size.
pub const GLYPH_EM: f32 = 0.6;

/// Glyphs in the widest quantity the ladder writes (`58.1k`).
pub const QUANTITY_GLYPHS: f32 = 5.0;

/// Width of that quantity at the smallest font, in pixels.
pub const QUANTITY_PX: f32 = QUANTITY_GLYPHS * GLYPH_EM * LADDER_MIN_FONT_PX;

/// Clearance kept around a quantity inside the body it is drawn in.
///
/// A pixel and a half a side: the body already sits inside a gap
/// ([`crate::style::DEFAULT_CANDLE_GAP`]) that keeps the digits off the next candle.
pub const QUANTITY_PADDING_PX: f32 = 3.0;

/// The share of a slot a candle body takes at the default style: what turns a
/// text budget into a candle width.
pub const TYPICAL_BODY_FRAC: f32 = 0.72;

/// Candle-width floors per level, in pixels — the typography budget of what
/// each level draws.
/// The two text levels are **derived, never chosen**: Compact fits one
/// quantity across the body, Detailed one per half of it. `detail_scale` moves
/// Profile, Compact and Detailed together.
pub const COMPACT_MIN_WIDTH: f32 = (QUANTITY_PX + QUANTITY_PADDING_PX) / TYPICAL_BODY_FRAC;

/// Profile's candle-width floor, in pixels.
pub const PROFILE_MIN_WIDTH: f32 = 12.0;

/// Marks' candle-width floor, in pixels.
pub const MARKS_MIN_WIDTH: f32 = 6.0;

/// Detailed's row-height floor, in pixels.
pub const DETAILED_MIN_ROW: f32 = 12.0;

/// Compact's row-height floor, in pixels.
pub const COMPACT_MIN_ROW: f32 = 11.0;

/// The tallest stretch the legend's "single rows at N× height" names. Past
/// it the rows are merged by the data's density, and "rows N" alone is honest.
pub const MAX_SPLIT_HINT_STRETCH: f32 = 10.0;

/// The clearance an in-candle style keeps either side of the body's axis.
pub const AXIS_CLEARANCE_PX: f32 = 2.0;

/// The ladder's Detailed floor: one quantity per half of the body, each with
/// its share of the padding and the clearance kept either side of the axis.
/// The app derives every style's floor from these terms and pins this one in a test.
pub const DETAILED_MIN_WIDTH: f32 =
    2.0 * (QUANTITY_PX + QUANTITY_PADDING_PX / 2.0 + AXIS_CLEARANCE_PX) / TYPICAL_BODY_FRAC;

/// How far past its typographic floor a text level is entered by default, so a
/// default chart gains and loses its numbers on the same wheel notch.
pub const LEVEL_ENTRY_MARGIN: f32 = 1.15;

/// The default candle width at which Compact (one number per row) starts, in
/// both zoom directions. The footprint config's `compact_from_px` moves it.
pub const COMPACT_FROM_PX: f32 = COMPACT_MIN_WIDTH * LEVEL_ENTRY_MARGIN;

/// The default candle width at which the ladder's Detailed starts, in both
/// zoom directions, moved by `detailed_from_px`; other styles keep their ratio to it.
pub const DETAILED_FROM_PX: f32 = DETAILED_MIN_WIDTH * LEVEL_ENTRY_MARGIN;

/// The two-sided dead band on the *row height* side of every footprint floor,
/// as a ratio: a coarser answer waits until the rows are 15% past failing the
/// current floor; a finer one is adopted only once they clear their own floor
/// by 15%, across one step only. Row height breathes with the price auto-fit;
/// candle width carries no band, as it moves only when the trader zooms.
pub(crate) const LEVEL_HYSTERESIS: f32 = 1.15;

/// The narrower row-height dead band between Marks and Profile: one wheel
/// step must reverse that transition, yet a 1% breath must not blink it.
pub(crate) const PROFILE_HYSTERESIS: f32 = 1.02;

/// Display-grouping multiples, smallest first. Integer multiples of the
/// capture grid keep row merges exact; round values keep the effective
/// grouping a number a trader can say out loud. It runs to 10 000x for a feed
/// stuck on the 0.01 fallback grid at an index future's 180 000.
pub const GROUP_SNAP: [i64; 16] = [
    1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000, 10_000,
];
