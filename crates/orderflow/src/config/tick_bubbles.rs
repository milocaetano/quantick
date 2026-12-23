//! Optional tick-chart spheres, independent of the native tape appearance.
use super::BubbleStyle;
use rust_decimal::{Decimal, prelude::FromPrimitive as _};
use serde::{Deserialize, Serialize};

/// The reference, in instrument units at full radius, that an invalid stored
/// value reads as ([`TickBubbleStyle::reference`]): replaced, never guessed
/// from the tape.
pub const FALLBACK_REFERENCE_QUANTITY: f64 = 40.0;

/// [`FALLBACK_REFERENCE_QUANTITY`] as the decimal [`TickBubbleStyle::reference`]
/// answers with, so the answer is total.
const FALLBACK_REFERENCE: Decimal = Decimal::from_parts(40, 0, 0, false, 0);

/// Full-size radius of [`TickBubbleStyle::fixed`], in logical pixels.
const FIXED_MAX_RADIUS: f32 = 32.0;
/// Smallest labelled disc of [`TickBubbleStyle::fixed`], in logical pixels.
const FIXED_LABEL_MIN_RADIUS: f32 = 8.0;

impl super::HeatmapConfig {
    /// Whether a change affects the tape or book. Tick painting has its own
    /// cache identity and must not restart their retained factual groups.
    #[must_use]
    pub fn same_tape_settings(&self, other: &Self) -> bool {
        self.without_painter_only() == other.without_painter_only()
    }

    /// These settings with every one only a painter reads at its default:
    /// equal results project equal frames.
    #[must_use]
    pub fn without_painter_only(&self) -> Self {
        let mut projected = self.clone();
        projected.volume_dots.tick_bubbles = None;
        projected.bubbles.viewport_scale = None;
        projected.bubbles.display_scale = Default::default();
        // A close only shown is no setting, and the worker's tape never reads it.
        projected.live_lane.drag_close = Default::default();
        projected
    }

    /// What the native tape's cells are folded under, compared by value:
    /// the settings but for those only a painter reads, the lane's width
    /// share and, on a native tape, its window. Equal results fold equal
    /// cells ([`TapeSeal`](crate::projection::TapeSeal)).
    #[must_use]
    pub fn tape_fold(&self) -> Self {
        let mut fold = self.without_painter_only().in_colours_of(&Self::default());
        fold.live_lane.width_share = Default::default();
        if self.native_tape() {
            fold.live_lane.window = Default::default();
        }
        fold
    }

    /// The tick spheres this config draws, with the theme they are painted in.
    #[must_use]
    pub fn tick_look(&self) -> Option<TickLook> {
        self.volume_dots
            .tick_bubbles
            .map(|tick| (tick, self.palette))
    }

    /// Whether a change only navigates the tape: how much market time it
    /// shows and how wide it is, with every other setting the same. The
    /// wheel and the divider send one per notch or drag frame, so it must
    /// not cost what a setting does.
    #[must_use]
    pub fn same_but_tape_navigation(&self, other: &Self) -> bool {
        let mut compared = other.clone();
        compared.live_lane.width_share = self.live_lane.width_share;
        compared.live_lane.window = self.live_lane.window;
        self.same_tape_settings(&compared)
    }

    /// Whether a change leaves every bubble holding the prints it held, drawn
    /// in the same mode: how it is shaded, sized or dimmed may differ.
    #[must_use]
    pub fn same_bubbles(&self, other: &Self) -> bool {
        let bubbles = |config: &Self| {
            (
                (config.price_grouping, config.display_grouping),
                (config.bubble_cluster_ms, config.bubble_dust_merge_ms),
                (config.bubble_region_rows, config.bubble_region_ms),
                (
                    config.live_lane.cluster_ms,
                    config.max_aggression_primitives,
                ),
                (config.native_tape(), config.volume_dots.enabled),
                config.bubbles.render_mode,
            )
        };
        bubbles(self) == bubbles(other)
    }

    /// Whether a change keeps the tape's painted groups
    /// ([`TapeDotMemory`](crate::projection::TapeDotMemory)): the same tape
    /// settings but for the lane's width share and the heat's colours. Native tape groups also survive
    /// a window change; other lanes regroup on zoom.
    #[must_use]
    pub fn same_tape_grouping(&self, other: &Self) -> bool {
        let mut compared = other.in_colours_of(self);
        compared.live_lane.width_share = self.live_lane.width_share;
        compared.live_lane.fold_market_closed = self.live_lane.fold_market_closed;
        compared.live_lane.market_hold = self.live_lane.market_hold;
        if self.native_tape() && other.native_tape() {
            compared.live_lane.window = self.live_lane.window;
        }
        self.same_tape_settings(&compared)
    }
}

#[cfg(test)]
#[path = "tick_bubbles_tests.rs"]
mod grouping_tests;

/// Tick spheres as a pane paints them: their style and the pane's theme.
pub type TickLook = (TickBubbleStyle, super::theme::PaletteChoice);

/// How the candle spheres choose their common quantity scale.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TickReferenceMode {
    /// The configured quantity is always the full-radius quantity.
    #[default]
    Fixed,
    /// The largest visible ordinary region, at least the configured quantity.
    VisibleMax,
}

impl TickReferenceMode {
    fn is_fixed(&self) -> bool {
        *self == Self::Fixed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TickBubbleStyle {
    /// Full-radius quantity in fixed mode, or the floor of the common visible
    /// reference in visible-max mode, while `viewport_scale` is absent. The
    /// viewport policy uses the exact visible maximum instead of this amount.
    /// Read through [`Self::reference`].
    pub reference_quantity: f64,
    /// Omitted values retain the fixed scale of existing saved styles.
    #[serde(default, skip_serializing_if = "TickReferenceMode::is_fixed")]
    pub reference_mode: TickReferenceMode,
    /// Exact visible-volume sizing with a common camera gain. Missing values
    /// preserve the fixed or visible-floor policy of saved appearances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport_scale: Option<super::ViewportBubbleScale>,
    /// Spheres merge inside regions of whole candles chosen by the zoom
    /// rather than inside one second of market time: zooming out pools
    /// neighbouring candles into one sphere, zooming in splits them again.
    /// Omitted values keep the one-second regions of saved appearances.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub zoom_regions: bool,
    /// Each zoom region is divided at the valleys of its volume-by-price
    /// profile instead: one sphere per peak, its area its volume, filled by
    /// its buy/sell imbalance. Peak spheres divide zoom regions, so they imply
    /// them. Read through [`Self::peaks`]. Omitted (`None`) is a look saved
    /// before the switch existed, which takes the value of the preset it
    /// otherwise wears; an untick is saved as `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_spheres: Option<bool>,
    /// Full-size radius in logical pixels.
    #[serde(serialize_with = "super::bubbles::serialize_short_f32")]
    pub max_radius: f32,
    /// Smallest disc eligible for an inside quantity label.
    #[serde(serialize_with = "super::bubbles::serialize_short_f32")]
    pub label_min_radius: f32,
    /// Sphere fill opacity; candle contours are painted afterwards.
    #[serde(serialize_with = "super::bubbles::serialize_short_f32")]
    pub opacity: f32,
}

impl TickBubbleStyle {
    /// Spheres of `reference_quantity` at full radius on a fixed scale, merged
    /// in market-time regions without peaks or a viewport scale, at a 32 px
    /// radius, an 8 px label floor and the default bubble opacity. Any other style
    /// sets its fields over this one.
    #[must_use]
    pub const fn fixed(reference_quantity: f64) -> Self {
        Self {
            reference_quantity,
            reference_mode: TickReferenceMode::Fixed,
            viewport_scale: None,
            zoom_regions: false,
            peak_spheres: None,
            max_radius: FIXED_MAX_RADIUS,
            label_min_radius: FIXED_LABEL_MIN_RADIUS,
            opacity: super::bubbles::DEFAULT_BUBBLE_OPACITY,
        }
    }

    pub fn sanitize(&mut self) {
        self.viewport_scale = self
            .viewport_scale
            .and_then(super::ViewportBubbleScale::sanitized);
        if usable_reference(self.reference_quantity).is_none() {
            self.reference_quantity = FALLBACK_REFERENCE_QUANTITY;
        }
        let style = self.bubbles();
        self.max_radius = style.max_radius;
        self.label_min_radius = style.label_min_radius;
        self.opacity = style.opacity;
    }

    /// The configured reference before any optional viewport presentation:
    /// [`Self::reference_quantity`] while it is a positive amount a decimal
    /// can hold, else [`FALLBACK_REFERENCE_QUANTITY`]. Without `viewport_scale`
    /// this is the fixed reference or visible-reference floor.
    #[must_use]
    pub fn reference(self) -> Decimal {
        usable_reference(self.reference_quantity).unwrap_or(FALLBACK_REFERENCE)
    }

    /// Whether each zoom region is divided at its peaks.
    #[must_use]
    pub fn peaks(self) -> bool {
        self.peak_spheres == Some(true)
    }

    #[must_use]
    pub fn bubbles(self) -> BubbleStyle {
        let mut style = BubbleStyle {
            max_radius: self.max_radius,
            label_min_radius: self.label_min_radius,
            opacity: self.opacity,
            show_trade_count: false,
            ..BubbleStyle::default()
        };
        style.sanitize();
        style
    }

    #[must_use]
    pub fn fingerprint(self) -> [u64; 8] {
        let viewport = self
            .viewport_scale
            .and_then(super::ViewportBubbleScale::sanitized);
        let density = viewport.map_or([0; 2], super::ViewportBubbleScale::fingerprint);
        [
            self.reference_quantity.to_bits(),
            u64::from(self.max_radius.to_bits()),
            u64::from(self.label_min_radius.to_bits()),
            u64::from(self.opacity.to_bits()),
            // The enumerated policies share one word: the reference mode in
            // its low bit, the region policy above it, peak spheres above that.
            self.reference_mode as u64
                | (u64::from(self.zoom_regions) << 1)
                | (u64::from(self.peaks()) << 2),
            u64::from(viewport.is_some()),
            density[0],
            density[1],
        ]
    }
}

/// What a pane changes on the tick preset it wears, from the settings panel
/// or `orderflow.bubbles.tick.set`: each `None` keeps the preset's own.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct TickTuning {
    /// [`TickBubbleStyle::peak_spheres`]: `Some` sets it.
    pub peak_spheres: Option<bool>,
    /// [`TickBubbleStyle::opacity`], sanitized like any stored opacity.
    pub opacity: Option<f32>,
}

impl TickTuning {
    /// The tuning `style` wears: every field it carries.
    #[must_use]
    pub fn worn(style: TickBubbleStyle) -> Self {
        Self {
            peak_spheres: style.peak_spheres,
            opacity: Some(style.opacity),
        }
    }

    /// This tuning, each field it leaves out taken from what `worn` wears.
    #[must_use]
    pub fn or_worn(self, worn: Option<TickBubbleStyle>) -> Self {
        let worn = worn.map(Self::worn).unwrap_or_default();
        Self {
            peak_spheres: self.peak_spheres.or(worn.peak_spheres),
            opacity: self.opacity.or(worn.opacity),
        }
    }

    /// `style` with this tuning applied.
    #[must_use]
    pub fn apply(self, mut style: TickBubbleStyle) -> TickBubbleStyle {
        style.peak_spheres = self.peak_spheres.or(style.peak_spheres);
        style.opacity = self.opacity.unwrap_or(style.opacity);
        style.sanitize();
        style
    }
}

/// `quantity` as a reference, when it is a positive amount a decimal holds.
fn usable_reference(quantity: f64) -> Option<Decimal> {
    Decimal::from_f64(quantity).filter(|reference| *reference > Decimal::ZERO)
}
