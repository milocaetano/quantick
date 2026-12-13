//! Pure, renderer-independent chart appearance.
//!
//! Structs here use sRGB byte triples and normalized opacities instead of egui
//! types, so preset selection, colour resolution and input sanitization stay
//! deterministic and unit-testable without a display.

pub const MIN_LINE_WIDTH: f32 = 0.5;
pub const MAX_LINE_WIDTH: f32 = 4.0;
/// Minimum candle-body width as a fraction of its bar slot.
pub const MIN_BODY_WIDTH_FRAC: f32 = 0.1;
pub const MAX_BODY_WIDTH_FRAC: f32 = 1.0;
/// Maximum configured corner radius; the renderer may reduce it to fit a small body.
pub const MAX_CORNER_RADIUS: f32 = 8.0;
/// Minimum body height in pixels, including doji candles.
pub const MIN_BODY_HEIGHT: f32 = 1.0;
/// Maximum configured minimum body height in pixels.
pub const MAX_BODY_HEIGHT: f32 = 12.0;
/// Least gap a trader can ask for between neighbouring candle bodies: none,
/// for the dense look some flow traders read tick charts in.
pub const MIN_CANDLE_GAP: f32 = 0.0;
/// Most gap that is still a chart of candles rather than a row of needles.
pub const MAX_CANDLE_GAP: f32 = 8.0;
/// The default gap, in pixels: the smallest that keeps one pixel of true
/// background between two antialiased edges. A proportion of the slot cannot
/// serve the zoomed-out end (at 3 px per slot, 28 % of it is under a pixel and
/// the candles read as one band); this is Lightweight Charts' rule
/// (`optimalCandlestickWidth`), stated as a configurable floor.
pub const DEFAULT_CANDLE_GAP: f32 = 2.0;
/// Narrowest a candle body is ever drawn, in pixels. A bar that vanishes is
/// worse than a bar touching its neighbour, so the gap yields before the body.
pub const MIN_BODY_WIDTH_PX: f32 = 1.0;

pub use quantick_appearance::PremultipliedRgba;
mod provenance;
pub use provenance::{ChartColorOwnership, ChartThemeSync};

const DEFAULT_BACKGROUND: [u8; 3] = [19, 23, 34];
const DEFAULT_GRID: [u8; 3] = [35, 41, 54];

const ORDER_FLOW_BULL_FILL: [u8; 3] = [38, 166, 154];
const ORDER_FLOW_BEAR_FILL: [u8; 3] = [239, 83, 80];
const ORDER_FLOW_BULL_OUTLINE: [u8; 3] = [104, 224, 201];
const ORDER_FLOW_BEAR_OUTLINE: [u8; 3] = [255, 137, 139];
const NEUTRAL_WICK: [u8; 3] = [160, 169, 184];

/// Whether a candle body has a translucent fill or leaves the underlying
/// order-flow layers completely visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandleBodyMode {
    Filled,
    /// Draw only the outline; no body fill primitive is produced.
    OutlineOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WickColorMode {
    /// Use the bullish or bearish outline RGB for the wick.
    MatchOutline,
    /// Use [`CandleStyle::wick`] for both directions.
    Custom,
}

/// Built-in candle appearances. Presets affect candles only, so applying one
/// never changes the user's background or grid.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CandlePreset {
    /// Low-opacity bodies and strong contours, designed for book heatmaps.
    #[default]
    OrderFlow,
    /// Translucent glass-like bodies with softer contours.
    Glass,
    /// No body fill, preserving every heatmap cell beneath the candle.
    OutlineOnly,
    /// Conventional nearly opaque candlesticks.
    Classic,
}

impl CandlePreset {
    /// Presets in stable UI order.
    pub const ALL: [Self; 4] = [
        Self::OrderFlow,
        Self::Glass,
        Self::OutlineOnly,
        Self::Classic,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OrderFlow => "Order flow",
            Self::Glass => "Glass",
            Self::OutlineOnly => "Outline only",
            Self::Classic => "Classic",
        }
    }

    /// Stable machine-readable value for structured diagnostics.
    #[must_use]
    pub const fn log_value(self) -> &'static str {
        match self {
            Self::OrderFlow => "order_flow",
            Self::Glass => "glass",
            Self::OutlineOnly => "outline_only",
            Self::Classic => "classic",
        }
    }

    /// Materialize this preset as a fully editable candle style.
    #[must_use]
    pub fn style(self) -> CandleStyle {
        match self {
            Self::OrderFlow => CandleStyle {
                body_mode: CandleBodyMode::Filled,
                bull_fill: ORDER_FLOW_BULL_FILL,
                bear_fill: ORDER_FLOW_BEAR_FILL,
                bull_outline: ORDER_FLOW_BULL_OUTLINE,
                bear_outline: ORDER_FLOW_BEAR_OUTLINE,
                fill_opacity: 0.20,
                outline_opacity: 0.96,
                outline_width: 1.25,
                show_wicks: true,
                wick_color_mode: WickColorMode::MatchOutline,
                wick: NEUTRAL_WICK,
                wick_opacity: 0.90,
                wick_width: 1.0,
                body_width_frac: 0.72,
                gap_px: DEFAULT_CANDLE_GAP,
                corner_radius: 0.75,
                min_body_height: 1.5,
                forming_opacity: 0.62,
            },
            Self::Glass => CandleStyle {
                body_mode: CandleBodyMode::Filled,
                bull_fill: [55, 204, 180],
                bear_fill: [245, 102, 105],
                bull_outline: [132, 235, 216],
                bear_outline: [255, 158, 160],
                fill_opacity: 0.35,
                outline_opacity: 0.82,
                outline_width: 1.0,
                show_wicks: true,
                wick_color_mode: WickColorMode::MatchOutline,
                wick: NEUTRAL_WICK,
                wick_opacity: 0.74,
                wick_width: 1.0,
                body_width_frac: 0.70,
                gap_px: DEFAULT_CANDLE_GAP,
                corner_radius: 1.25,
                min_body_height: 1.5,
                forming_opacity: 0.58,
            },
            Self::OutlineOnly => CandleStyle {
                body_mode: CandleBodyMode::OutlineOnly,
                bull_fill: ORDER_FLOW_BULL_FILL,
                bear_fill: ORDER_FLOW_BEAR_FILL,
                bull_outline: [110, 232, 207],
                bear_outline: [255, 143, 145],
                fill_opacity: 0.0,
                outline_opacity: 0.98,
                outline_width: 1.35,
                show_wicks: true,
                wick_color_mode: WickColorMode::MatchOutline,
                wick: NEUTRAL_WICK,
                wick_opacity: 0.92,
                wick_width: 1.0,
                body_width_frac: 0.72,
                gap_px: DEFAULT_CANDLE_GAP,
                corner_radius: 0.75,
                min_body_height: 1.5,
                forming_opacity: 0.68,
            },
            Self::Classic => CandleStyle {
                body_mode: CandleBodyMode::Filled,
                bull_fill: [38, 166, 154],
                bear_fill: [239, 83, 80],
                bull_outline: [38, 166, 154],
                bear_outline: [239, 83, 80],
                fill_opacity: 1.0,
                outline_opacity: 1.0,
                outline_width: 1.0,
                show_wicks: true,
                wick_color_mode: WickColorMode::MatchOutline,
                wick: NEUTRAL_WICK,
                wick_opacity: 1.0,
                wick_width: 1.0,
                body_width_frac: 0.70,
                gap_px: DEFAULT_CANDLE_GAP,
                corner_radius: 0.0,
                min_body_height: 1.0,
                forming_opacity: 0.50,
            },
        }
    }

    /// Detect an unchanged built-in preset. Any user customization returns
    /// `None`, allowing the UI and logs to report a truthful `custom` state.
    #[must_use]
    pub fn detect(style: &CandleStyle) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.style() == *style)
    }
}

impl CandlePreset {
    /// The built-in preset a trader or an operator named, by its label
    /// (`Order flow`) or its log value (`order_flow`), ignoring case — the
    /// one reading a click, a saved name and a control call share.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL.into_iter().find(|preset| {
            preset.label().eq_ignore_ascii_case(name)
                || preset.log_value().eq_ignore_ascii_case(name)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandleStyle {
    pub body_mode: CandleBodyMode,
    /// Body fill colour for up (`close >= open`) candles.
    pub bull_fill: [u8; 3],
    pub bear_fill: [u8; 3],
    pub bull_outline: [u8; 3],
    pub bear_outline: [u8; 3],
    /// Body fill opacity in `[0, 1]`.
    pub fill_opacity: f32,
    /// Body contour opacity in `[0, 1]`.
    pub outline_opacity: f32,
    /// Body contour width in pixels.
    pub outline_width: f32,
    pub show_wicks: bool,
    pub wick_color_mode: WickColorMode,
    /// Common wick RGB when [`WickColorMode::Custom`] is selected.
    pub wick: [u8; 3],
    /// Wick opacity in `[0, 1]`.
    pub wick_opacity: f32,
    /// Wick width in pixels.
    pub wick_width: f32,
    /// Candle body width as a fraction of its bar slot.
    pub body_width_frac: f32,
    /// Least air kept between neighbouring candle bodies, in pixels: see
    /// [`DEFAULT_CANDLE_GAP`] for why a proportion alone cannot keep them apart.
    pub gap_px: f32,
    /// Body corner radius in pixels.
    pub corner_radius: f32,
    /// Smallest rendered body height in pixels, including doji candles.
    pub min_body_height: f32,
    /// Alpha multiplier applied to all parts of the still-forming candle.
    pub forming_opacity: f32,
}

impl CandleStyle {
    #[must_use]
    pub fn clamped_width_frac(&self) -> f32 {
        finite_range(
            self.body_width_frac,
            MIN_BODY_WIDTH_FRAC,
            MAX_BODY_WIDTH_FRAC,
            0.70,
        )
    }

    #[must_use]
    pub fn clamped_gap_px(&self) -> f32 {
        finite_range(
            self.gap_px,
            MIN_CANDLE_GAP,
            MAX_CANDLE_GAP,
            DEFAULT_CANDLE_GAP,
        )
    }

    /// Whether the trader sized these bodies: a body width or gap that no
    /// built-in preset ships. The time chart's whole-pixel candles take
    /// TradingView's width, and only a body the trader asked for narrows it
    /// (`quantick_chart::candle_pixels::CandleRun::for_frame`).
    #[must_use]
    pub fn sizes_its_body(&self) -> bool {
        let asked = (self.clamped_width_frac(), self.clamped_gap_px());
        !CandlePreset::ALL.into_iter().any(|preset| {
            let shipped = preset.style();
            (shipped.clamped_width_frac(), shipped.clamped_gap_px()) == asked
        })
    }

    /// Half the width of a candle body drawn in a `slot_px`-wide bar slot: the
    /// tighter of [`clamped_width_frac`](Self::clamped_width_frac) of the slot
    /// and the slot less [`clamped_gap_px`](Self::clamped_gap_px), never under
    /// [`MIN_BODY_WIDTH_PX`].
    #[must_use]
    pub fn body_half_width(&self, slot_px: f32) -> f32 {
        let slot = if slot_px.is_finite() {
            slot_px.max(0.0)
        } else {
            0.0
        };
        let by_fraction = slot * self.clamped_width_frac();
        let by_gap = slot - self.clamped_gap_px();
        by_fraction.min(by_gap).max(MIN_BODY_WIDTH_PX) / 2.0
    }

    /// Resolve direction, body mode, forming state and unsafe numeric inputs to
    /// a finite paint description. RGB bytes are copied without modification;
    /// only alpha and geometry values are sanitized.
    #[must_use]
    pub fn resolved(&self, up: bool, forming: bool) -> ResolvedCandlePaint {
        let fill_rgb = if up { self.bull_fill } else { self.bear_fill };
        let outline_rgb = if up {
            self.bull_outline
        } else {
            self.bear_outline
        };
        let forming_factor = if forming {
            unit_interval(self.forming_opacity, 0.62)
        } else {
            1.0
        };

        let fill = match self.body_mode {
            CandleBodyMode::Filled => Some(rgba(
                fill_rgb,
                unit_interval(self.fill_opacity, 0.20) * forming_factor,
            )),
            CandleBodyMode::OutlineOnly => None,
        };
        let outline = rgba(
            outline_rgb,
            unit_interval(self.outline_opacity, 0.96) * forming_factor,
        );
        let wick = self.show_wicks.then(|| {
            let rgb = match self.wick_color_mode {
                WickColorMode::MatchOutline => outline_rgb,
                WickColorMode::Custom => self.wick,
            };
            rgba(rgb, unit_interval(self.wick_opacity, 0.90) * forming_factor)
        });

        ResolvedCandlePaint {
            fill,
            outline,
            wick,
            outline_width: finite_range(self.outline_width, MIN_LINE_WIDTH, MAX_LINE_WIDTH, 1.0),
            wick_width: finite_range(self.wick_width, MIN_LINE_WIDTH, MAX_LINE_WIDTH, 1.0),
            corner_radius: finite_range(self.corner_radius, 0.0, MAX_CORNER_RADIUS, 0.0),
            min_body_height: finite_range(
                self.min_body_height,
                MIN_BODY_HEIGHT,
                MAX_BODY_HEIGHT,
                MIN_BODY_HEIGHT,
            ),
        }
    }

    /// Resolve with an indicator's bar paint (`barcolor`) standing in for the
    /// direction colours. `None` is exactly [`resolved`](CandleStyle::resolved).
    ///
    /// The paint decides **which** colour, never **how much**: body mode,
    /// widths, radius and forming dimming stay the trader's, and the opacities
    /// are multiplied rather than replaced, so an indicator cannot make candles
    /// opaque over the heatmap the OrderFlow preset exists to keep visible.
    #[must_use]
    pub fn resolved_painted(
        &self,
        up: bool,
        forming: bool,
        paint: Option<[u8; 4]>,
    ) -> ResolvedCandlePaint {
        let base = self.resolved(up, forming);
        let Some([r, g, b, paint_alpha]) = paint else {
            return base;
        };
        // u8 * u8 / 255 in u16: 255 is the identity, and no intermediate
        // rounds away a visible step.
        let scale = |alpha: u8| ((u16::from(alpha) * u16::from(paint_alpha)) / 255) as u8;
        ResolvedCandlePaint {
            fill: base.fill.map(|[.., a]| [r, g, b, scale(a)]),
            outline: {
                let [.., a] = base.outline;
                [r, g, b, scale(a)]
            },
            wick: base.wick.map(|[.., a]| [r, g, b, scale(a)]),
            ..base
        }
    }
}

impl Default for CandleStyle {
    fn default() -> Self {
        CandlePreset::OrderFlow.style()
    }
}

/// A renderer-ready candle paint description.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedCandlePaint {
    /// Direction-specific body RGBA, or `None` in outline-only mode.
    pub fill: Option<[u8; 4]>,
    pub outline: [u8; 4],
    /// Resolved wick RGBA, or `None` when wicks are hidden.
    pub wick: Option<[u8; 4]>,
    /// Sanitized contour width in pixels.
    pub outline_width: f32,
    /// Sanitized wick width in pixels.
    pub wick_width: f32,
    /// Sanitized corner radius in pixels.
    pub corner_radius: f32,
    /// Sanitized minimum body height in pixels.
    pub min_body_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasStyle {
    pub background_enabled: bool,
    pub background: [u8; 3],
    /// Whether horizontal price grid lines are rendered.
    pub grid_enabled: bool,
    /// Whether vertical time grid lines are rendered, one at each time label.
    pub time_grid_enabled: bool,
    /// Grid RGB, shared by both directions.
    pub grid: [u8; 3],
    /// Grid opacity in `[0, 1]`, shared by both directions.
    pub grid_opacity: f32,
}

impl CanvasStyle {
    /// Background RGBA suitable for direct renderer conversion. A disabled
    /// background resolves to canonical transparent black.
    #[must_use]
    pub fn background_rgba(&self) -> [u8; 4] {
        if self.background_enabled {
            rgba(self.background, 1.0)
        } else {
            [0, 0, 0, 0]
        }
    }

    /// Grid RGBA suitable for direct renderer conversion, or `None` when grid
    /// painting is disabled.
    #[must_use]
    pub fn grid_rgba(&self) -> Option<[u8; 4]> {
        self.grid_enabled.then(|| self.grid_paint())
    }

    /// Vertical grid RGBA, or `None` when the time grid is off.
    #[must_use]
    pub fn time_grid_rgba(&self) -> Option<[u8; 4]> {
        self.time_grid_enabled.then(|| self.grid_paint())
    }

    fn grid_paint(&self) -> [u8; 4] {
        rgba(self.grid, unit_interval(self.grid_opacity, 0.65))
    }
}

impl Default for CanvasStyle {
    fn default() -> Self {
        Self {
            background_enabled: true,
            background: DEFAULT_BACKGROUND,
            grid_enabled: true,
            // A fresh chart takes its theme's answer (`chart_time_grid`); off
            // here is what a style saved before the switch existed loads as.
            time_grid_enabled: false,
            grid: DEFAULT_GRID,
            grid_opacity: 0.65,
        }
    }
}

/// Complete chart appearance, keeping candle and canvas concerns separate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChartStyle {
    /// Per-field provenance; geometry and visibility are always authored.
    pub ownership: ChartColorOwnership,
    pub candles: CandleStyle,
    pub canvas: CanvasStyle,
}

impl Default for ChartStyle {
    fn default() -> Self {
        Self {
            ownership: ChartColorOwnership::inherited(),
            candles: CandlePreset::OrderFlow.style(),
            canvas: CanvasStyle::default(),
        }
    }
}

/// One sitting of the appearance window: the style it opened on, which its
/// Reset puts back. Empty while the window is closed, so a Reset can never
/// reach back to an appearance from an earlier sitting.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StyleEdit {
    opened_on: Option<ChartStyle>,
}

impl StyleEdit {
    /// Remember `current` as the sitting's starting point, unless a sitting
    /// is already under way: the first look is the one Reset returns to.
    pub fn begin(&mut self, current: ChartStyle) {
        self.opened_on.get_or_insert(current);
    }

    /// The window closed: forget the starting point.
    pub fn end(&mut self) {
        self.opened_on = None;
    }

    /// The style the sitting opened on, while one is under way.
    #[must_use]
    pub fn opened_on(&self) -> Option<ChartStyle> {
        self.opened_on
    }

    /// What Reset applies: the starting point, when there is one and the
    /// chart has moved away from it. `None` means nothing to undo.
    #[must_use]
    pub fn reset(&self, current: &ChartStyle) -> Option<ChartStyle> {
        self.opened_on.filter(|opened| opened != current)
    }
}

/// Clamp a floating-point value while giving NaN a deterministic fallback;
/// infinities clamp to the corresponding bound.
fn finite_range(value: f32, min: f32, max: f32, nan_fallback: f32) -> f32 {
    if value.is_nan() {
        nan_fallback.clamp(min, max)
    } else {
        value.clamp(min, max)
    }
}

fn unit_interval(value: f32, nan_fallback: f32) -> f32 {
    finite_range(value, 0.0, 1.0, nan_fallback)
}

fn rgba(rgb: [u8; 3], opacity: f32) -> [u8; 4] {
    let alpha = (unit_interval(opacity, 1.0) * 255.0).round() as u8;
    [rgb[0], rgb[1], rgb[2], alpha]
}

/// Whether a bar reads as bullish, and so which of the two candle colours it
/// wears.
///
/// A bar that closed exactly where it opened counts as bullish, which also
/// makes a freshly opened forming bar — where close still equals open — start
/// on the up colour rather than flickering.
///
/// Shared so that everything colouring by direction agrees by construction:
/// the candle and the last-price chip sit on the same canvas at the same
/// price, and a reader would take any disagreement between them as data.
#[must_use]
pub fn is_bullish(bar: &quantick_engine::Bar) -> bool {
    bar.close >= bar.open
}

#[cfg(test)]
#[path = "style_inline_tests.rs"]
mod style_inline_tests;

#[cfg(test)]
#[path = "style_tests.rs"]
mod style_tests;
