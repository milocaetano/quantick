//! The aggression-bubble family: [`BubbleStyle`], the three enums it is made
//! of, the φ ladder its default radii are rungs of, and the short-float
//! serializer that keeps the presets file reviewable.
//!
//! Every field here is display-only. The parent module owns the shared
//! validation (`finite_clamp`) and the [`HeatmapConfig`](super::HeatmapConfig)
//! that carries one of these.

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;
use serde::{Deserialize, Serialize};

use super::finite_clamp;
use crate::history::AggressorSide;

/// The golden ratio, φ: the aggression layer's proportions are steps on this
/// one ladder. Radius is area-proportional, so a φ step in radius is a φ² ≈
/// 2.6× step in quantity. Not used for pixel floors or alphas.
pub const PHI: f32 = 1.618_034;
/// 1/φ ≈ 0.618. Each rung derives from the last so the ladder cannot drift.
pub const INV_PHI: f32 = 1.0 / PHI;
/// 1/φ² ≈ 0.382 — see [`PHI`].
pub const INV_PHI_2: f32 = INV_PHI / PHI;
/// 1/φ³ ≈ 0.236. The bottom rung `1/φ⁴` has no caller, so it is written as
/// `INV_PHI_3 / PHI` where needed.
pub const INV_PHI_3: f32 = INV_PHI_2 / PHI;
/// The golden angle, 360°/φ² ≈ 137.5°, in radians: the sweep of a fully
/// consuming print's crown, short of the rim so the crown never closes into a
/// second circle.
pub const GOLDEN_ANGLE: f32 = std::f32::consts::TAU * INV_PHI_2;
/// Default alpha applied to aggression bubbles: high enough to occlude rather
/// than tint the heat cell, short of opaque.
pub const DEFAULT_BUBBLE_OPACITY: f32 = 0.9;
/// Default on-screen radius, in points, of the largest aggression bubble.
pub const DEFAULT_BUBBLE_MAX_RADIUS: f32 = 15.0;
pub const MIN_BUBBLE_MAX_RADIUS: f32 = 4.0;
pub const MAX_BUBBLE_MAX_RADIUS: f32 = 48.0;
/// Largest accepted radius for the smallest drawn bubble.
pub const MAX_BUBBLE_MIN_RADIUS: f32 = 12.0;
/// Default radius of the smallest drawn print: the `max / φ⁴` rung. A literal
/// rounded to `SERIALIZED_FLOAT_PLACES`, so a preset round trip cannot drift.
pub const DEFAULT_BUBBLE_MIN_RADIUS: f32 = 2.1885;
/// Default radius at which a bubble can afford its dressing (the `max / φ³`
/// rung): below ~3.5px hue no longer separates sides, so a print is one flat
/// disc, which also bounds per-frame tessellation.
pub const DEFAULT_DETAIL_MIN_RADIUS: f32 = 3.541;
/// Default radius, in pixels, below which a bubble is unreadable on its own.
/// The `max / φ²` rung, and the floor the crown and the pie split gate on.
pub const DEFAULT_READABLE_MIN_RADIUS: f32 = 5.7295;
/// Default half-length of the vertical front, as a multiple of the radius
/// (`1/φ`). Only [`ConsumptionMark::Front`] reads it.
pub const DEFAULT_FRONT_LENGTH_SCALE: f32 = 0.618;
/// Smallest radius that gets a label, as a fraction of
/// [`DEFAULT_BUBBLE_MAX_RADIUS`]: not a φ rung, only the largest prints have
/// room for (costly) text.
pub const DEFAULT_LABEL_MIN_RADIUS_SHARE: f32 = 0.9;
/// Smallest radius that gets a label, in pixels.
pub const DEFAULT_LABEL_MIN_RADIUS: f32 =
    DEFAULT_BUBBLE_MAX_RADIUS * DEFAULT_LABEL_MIN_RADIUS_SHARE;
/// Largest accepted readability floor.
pub const MAX_READABLE_MIN_RADIUS: f32 = 32.0;
/// Default edge darkening of a sphere-rendered bubble: enough that piled
/// bubbles keep a boundary, short of a black outline.
pub const DEFAULT_SPHERE_SHADING: f32 = 0.34;
/// Default highlight strength of a sphere-rendered bubble; harder washes the
/// sell core out to pink.
pub const DEFAULT_SPHERE_HIGHLIGHT: f32 = 0.18;

/// How the quantity that maps to a full-size bubble is chosen.
///
/// The automatic modes measure the whole recorded tape, never the visible
/// window, so zoom never rescales a print. `VisibleP99` keeps one outlier from
/// shrinking every print to a dot; `VisibleMax` keeps strict ordering; `Fixed`
/// means the same size across sessions. The `Visible*` names are wire format.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleSizeReference {
    /// 99th percentile of the recorded clustered prints.
    #[default]
    VisibleP99,
    /// The largest recorded clustered print.
    VisibleMax,
    /// An explicit quantity, [`BubbleStyle::size_reference_quantity`].
    Fixed,
}

/// How a print that ate resting liquidity says so.
///
/// No mark works by subtraction (a dark stroke vanishes on the canvas) or
/// crosses the disc, whose area is the quantity reading.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsumptionMark {
    /// An open arc outside the rim on the eaten side of the book: above for
    /// buys, below for sells. Arc length carries the matched share, from
    /// [`INV_PHI_2`] of the [`GOLDEN_ANGLE`] to the whole golden angle.
    #[default]
    Crown,
    /// A vertical line through the bubble, kept for presets that ask for it.
    Front,
    /// No consumption mark; the heat map still shows whether the level refilled.
    None,
}

impl ConsumptionMark {
    /// Whether this mark draws the vertical front.
    #[must_use]
    pub fn is_front(self) -> bool {
        matches!(self, Self::Front)
    }
}

/// How a bubble's fill is painted. `Sphere` shades each bubble so overlapping
/// prints keep a boundary. Purely visual: geometry, clustering and liquidity
/// association are identical in both modes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BubbleRenderMode {
    #[default]
    Flat,
    Sphere,
}

/// Decimal places kept when a bubble float is written to the presets file.
const SERIALIZED_FLOAT_PLACES: i32 = 4;

/// Serialize an `f32` as a short decimal, so the git-tracked presets file
/// reads `0.78` rather than the `f64` expansion `0.7799999713897705`.
pub(super) fn serialize_short_f32<S>(value: &f32, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let scale = 10_f64.powi(SERIALIZED_FLOAT_PLACES);
    let rounded = (f64::from(*value) * scale).round() / scale;
    serializer.serialize_f64(rounded)
}

/// Everything the "aggression bubbles" panel owns: bubble geometry, colour,
/// labels and the consumption marks.
///
/// Every field is display-only. [`min_quantity`](Self::min_quantity) and the
/// size reference decide which bubbles are drawn and how large — never what is
/// captured, retained, or associated with an L2 reduction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BubbleStyle {
    /// Radius of the smallest drawn print, in pixels.
    #[serde(serialize_with = "serialize_short_f32")]
    pub min_radius: f32,
    /// Radius of a full-size print, in pixels. Area stays proportional to
    /// quantity between the two.
    #[serde(serialize_with = "serialize_short_f32")]
    pub max_radius: f32,
    /// Alpha of the bubble fill.
    #[serde(serialize_with = "serialize_short_f32")]
    pub opacity: f32,
    /// Rim stroke width; zero draws no rim.
    #[serde(serialize_with = "serialize_short_f32")]
    pub outline_width: f32,
    /// Soft halo drawn behind the fill, as a fraction of full alpha.
    #[serde(serialize_with = "serialize_short_f32")]
    pub halo_strength: f32,
    /// Bubbles below this radius are drawn as a plain dot (no halo, rim or
    /// impact ring). Raising it trades detail for frame time on a fast tape.
    #[serde(serialize_with = "serialize_short_f32")]
    pub detail_min_radius: f32,
    /// Radius, in pixels, below which a bubble cannot be read on its own: the
    /// floor the dust merge and [`hollow_small_buys`](Self::hollow_small_buys)
    /// gate on. Not [`detail_min_radius`](Self::detail_min_radius), which
    /// sphere presets set at or below `min_radius`.
    #[serde(serialize_with = "serialize_short_f32")]
    pub readable_min_radius: f32,
    /// Whether buy prints below [`readable_min_radius`](Self::readable_min_radius)
    /// are drawn as an open ring instead of a solid dot. Off by default: at
    /// speck size the ring carries less green than the dot.
    pub hollow_small_buys: bool,
    /// Whether the fill is a flat disc or a shaded sphere.
    pub render_mode: BubbleRenderMode,
    /// How much a sphere-rendered bubble darkens toward its rim. Zero shades
    /// nothing (the fill reads flat again); one pushes the rim to black.
    #[serde(serialize_with = "serialize_short_f32")]
    pub sphere_shading: f32,
    /// Strength of the off-center light spot on a sphere-rendered bubble.
    #[serde(serialize_with = "serialize_short_f32")]
    pub sphere_highlight: f32,
    /// How the full-size reference quantity is chosen.
    pub size_reference: BubbleSizeReference,
    /// Quantity mapped to [`max_radius`](Self::max_radius) when the reference
    /// is [`BubbleSizeReference::Fixed`]. Stable native tapes with a typed
    /// grouping reference use this only for drawing; their groups keep that
    /// original reference. Their minimum radius reserves visible area for dust.
    pub size_reference_quantity: f64,
    /// Native Tape presentation only: normalize areas to the final visible
    /// group maximum and apply a common camera factor after grouping. Missing
    /// settings preserve the existing fixed or automatic sizing policy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport_scale: Option<super::ViewportBubbleScale>,
    /// Independent manual radius gains applied only after grouping and layout.
    #[serde(skip_serializing_if = "super::BubbleDisplayScale::is_identity")]
    pub display_scale: super::BubbleDisplayScale,
    /// Prints below this exact quantity are not drawn. Zero draws everything.
    ///
    /// Applied after liquidity association, so hiding small prints never turns
    /// an aggression-aligned reduction into an unattributed one.
    pub min_quantity: f64,
    /// Vertical separation, in pixels, between the two sides (buys up, sells
    /// down). Deliberately unfaithful to price so a one-tick spread does not
    /// stack both sides on one row. Zero restores exact placement.
    #[serde(serialize_with = "serialize_short_f32")]
    pub side_offset: f32,
    /// How a bubble that ate resting liquidity says so. A preset without this
    /// key opens wearing the crown.
    pub consumption_mark: ConsumptionMark,
    /// Width of the vertical front, in pixels. Unused by
    /// [`ConsumptionMark::Crown`], whose width is a proportion of the radius.
    #[serde(serialize_with = "serialize_short_f32")]
    pub front_width: f32,
    /// Half-length of the front as a multiple of the bubble radius.
    #[serde(serialize_with = "serialize_short_f32")]
    pub front_length_scale: f32,
    /// Whether a consuming bubble draws a ring around its rim.
    pub show_impact_ring: bool,
    /// Width of that ring, in pixels.
    #[serde(serialize_with = "serialize_short_f32")]
    pub impact_ring_width: f32,
    /// Length of the consumption trail leaking to the right, in pixels. Zero
    /// draws no trail.
    #[serde(serialize_with = "serialize_short_f32")]
    pub trail_length: f32,
    /// Alpha of the trail at the bubble's edge; it fades to nothing.
    #[serde(serialize_with = "serialize_short_f32")]
    pub trail_opacity: f32,
    /// Whether large bubbles print their quantity.
    pub show_quantity_labels: bool,
    /// Whether large bubbles print how many trades they cluster.
    pub show_trade_count: bool,
    /// Smallest radius that gets a label at all.
    #[serde(serialize_with = "serialize_short_f32")]
    pub label_min_radius: f32,
    /// Buy-side colour override; absent follows the theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buy_color: Option<[u8; 3]>,
    /// Sell-side colour override; absent follows the theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sell_color: Option<[u8; 3]>,
    /// Consumption-front colour override; absent follows the theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front_color: Option<[u8; 3]>,
    /// Trail colour override; absent follows the front colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trail_color: Option<[u8; 3]>,
    /// Label colour override; absent follows the theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_color: Option<[u8; 3]>,
}

impl Default for BubbleStyle {
    fn default() -> Self {
        Self {
            min_radius: DEFAULT_BUBBLE_MIN_RADIUS,
            max_radius: DEFAULT_BUBBLE_MAX_RADIUS,
            opacity: DEFAULT_BUBBLE_OPACITY,
            // Zero: a sub-pixel stroke antialiases into a grey fringe, and the
            // sphere's darkened rim already is the boundary.
            outline_width: 0.0,
            halo_strength: 0.1,
            detail_min_radius: DEFAULT_DETAIL_MIN_RADIUS,
            readable_min_radius: DEFAULT_READABLE_MIN_RADIUS,
            hollow_small_buys: false,
            // Shading is what keeps piled bubbles countable where their rims
            // coincide, which a dense tape does constantly.
            render_mode: BubbleRenderMode::Sphere,
            sphere_shading: DEFAULT_SPHERE_SHADING,
            sphere_highlight: DEFAULT_SPHERE_HIGHLIGHT,
            size_reference: BubbleSizeReference::VisibleP99,
            size_reference_quantity: 100.0,
            viewport_scale: None,
            display_scale: super::BubbleDisplayScale::default(),
            min_quantity: 0.0,
            // Wide enough that two prints on one price row visibly straddle it.
            side_offset: 3.0,
            consumption_mark: ConsumptionMark::Crown,
            front_width: 1.6,
            front_length_scale: DEFAULT_FRONT_LENGTH_SCALE,
            // The crown already says it; a closed ring blurs the disc's edge.
            show_impact_ring: false,
            impact_ring_width: 1.4,
            // Off: the trail painted over the heat map that shows whether the
            // level refilled.
            trail_length: 0.0,
            trail_opacity: 0.45,
            show_quantity_labels: true,
            show_trade_count: true,
            label_min_radius: DEFAULT_LABEL_MIN_RADIUS,
            buy_color: None,
            sell_color: None,
            front_color: None,
            trail_color: None,
            label_color: None,
        }
    }
}

/// On-screen radius, in pixels, of a bubble of normalized `size` drawn on the
/// radius range `minimum..=maximum`. Area, not radius, is proportional to
/// quantity, so the radius interpolates on the square.
#[must_use]
pub fn bubble_radius(size: f32, minimum: f32, maximum: f32) -> f32 {
    let size = if size.is_finite() {
        size.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let minimum = minimum.max(0.0);
    let maximum = maximum.max(minimum);
    (minimum.powi(2) + size.powi(2) * (maximum.powi(2) - minimum.powi(2))).sqrt()
}

/// Gap between a bubble's rim and the halo behind it, as a fraction of the
/// radius, and the pixel range it is held to.
const HALO_PADDING_SCALE: f32 = 0.2;
const HALO_MIN_PADDING_PX: f32 = 2.0;
const HALO_MAX_PADDING_PX: f32 = 5.0;

#[must_use]
pub fn bubble_halo_padding(radius: f32) -> f32 {
    (radius * HALO_PADDING_SCALE).clamp(HALO_MIN_PADDING_PX, HALO_MAX_PADDING_PX)
}

/// Gap between a bubble's rim and its impact ring, as a fraction of the
/// radius, and the pixel range it is held to.
const IMPACT_RING_PADDING_SCALE: f32 = 0.16;
const IMPACT_RING_MIN_PADDING_PX: f32 = 1.6;
const IMPACT_RING_MAX_PADDING_PX: f32 = 3.5;

#[must_use]
pub fn bubble_impact_ring_padding(radius: f32) -> f32 {
    (radius * IMPACT_RING_PADDING_SCALE)
        .clamp(IMPACT_RING_MIN_PADDING_PX, IMPACT_RING_MAX_PADDING_PX)
}

/// Vertical nudge, in pixels, that keeps the two sides off the same row: buys
/// toward the ask, sells toward the bid. A price direction, so `inverted`
/// mirrors it with the chart. Screen y grows downward.
#[must_use]
pub const fn side_offset_y(side: AggressorSide, offset: f32, inverted: bool) -> f32 {
    let toward_ask = match side {
        AggressorSide::Buy => -offset,
        AggressorSide::Sell => offset,
    };
    if inverted { -toward_ask } else { toward_ask }
}

impl BubbleStyle {
    /// The side nudge a frame's bubbles take: [`side_offset`](Self::side_offset),
    /// or none for volume dots, which sit exactly on their level.
    #[must_use]
    pub fn side_offset_for(&self, volume_dots: bool) -> f32 {
        if volume_dots { 0.0 } else { self.side_offset }
    }

    /// Clamp every numeric field to a value that is safe for geometry and math.
    pub fn sanitize(&mut self) {
        self.min_radius = finite_clamp(
            self.min_radius,
            0.5,
            MAX_BUBBLE_MIN_RADIUS,
            DEFAULT_BUBBLE_MIN_RADIUS,
        );
        self.max_radius = finite_clamp(
            self.max_radius,
            self.min_radius,
            MAX_BUBBLE_MAX_RADIUS,
            DEFAULT_BUBBLE_MAX_RADIUS,
        );
        self.opacity = finite_clamp(self.opacity, 0.05, 1.0, DEFAULT_BUBBLE_OPACITY);
        self.outline_width = finite_clamp(self.outline_width, 0.0, 6.0, 0.0);
        self.halo_strength = finite_clamp(self.halo_strength, 0.0, 1.0, 0.1);
        self.detail_min_radius =
            finite_clamp(self.detail_min_radius, 0.0, 32.0, DEFAULT_DETAIL_MIN_RADIUS);
        self.readable_min_radius = finite_clamp(
            self.readable_min_radius,
            0.0,
            MAX_READABLE_MIN_RADIUS,
            DEFAULT_READABLE_MIN_RADIUS,
        );
        self.sphere_shading = finite_clamp(self.sphere_shading, 0.0, 1.0, DEFAULT_SPHERE_SHADING);
        self.sphere_highlight =
            finite_clamp(self.sphere_highlight, 0.0, 1.0, DEFAULT_SPHERE_HIGHLIGHT);
        if !self.size_reference_quantity.is_finite() || self.size_reference_quantity <= 0.0 {
            self.size_reference_quantity = 100.0;
        }
        self.viewport_scale = self
            .viewport_scale
            .and_then(super::ViewportBubbleScale::sanitized);
        self.display_scale = self.display_scale.sanitized();
        if !self.min_quantity.is_finite() || self.min_quantity < 0.0 {
            self.min_quantity = 0.0;
        }
        self.side_offset = finite_clamp(self.side_offset, 0.0, 40.0, 3.0);
        self.front_width = finite_clamp(self.front_width, 0.5, 12.0, 1.6);
        self.front_length_scale = finite_clamp(
            self.front_length_scale,
            0.2,
            8.0,
            DEFAULT_FRONT_LENGTH_SCALE,
        );
        self.impact_ring_width = finite_clamp(self.impact_ring_width, 0.5, 8.0, 1.4);
        self.trail_length = finite_clamp(self.trail_length, 0.0, 120.0, 0.0);
        self.trail_opacity = finite_clamp(self.trail_opacity, 0.0, 1.0, 0.45);
        self.label_min_radius =
            finite_clamp(self.label_min_radius, 4.0, 64.0, DEFAULT_LABEL_MIN_RADIUS);
    }

    /// Quantity at which a print stops being dust: the exact quantity whose
    /// bubble lands on [`readable_min_radius`](Self::readable_min_radius), by
    /// inverting the renderer's area mapping. `None` means nothing can be dust:
    /// no reference, or a floor already at the smallest drawn radius.
    #[must_use]
    pub fn dust_quantity(&self, reference: Decimal) -> Option<Decimal> {
        if reference <= Decimal::ZERO || self.readable_min_radius <= self.min_radius {
            return None;
        }
        let span = self.max_radius.powi(2) - self.min_radius.powi(2);
        if span <= 0.0 {
            return None;
        }
        let size_sq = (self.readable_min_radius.powi(2) - self.min_radius.powi(2)) / span;
        Decimal::from_f32(size_sq.clamp(0.0, 1.0)).map(|share| reference * share)
    }

    /// Exact quantity below which a print is not drawn, if any.
    #[must_use]
    pub fn min_quantity_decimal(&self) -> Option<Decimal> {
        (self.min_quantity > 0.0)
            .then(|| Decimal::from_f64_retain(self.min_quantity))
            .flatten()
    }

    /// Explicit full-size quantity, when the reference is fixed.
    #[must_use]
    pub fn fixed_reference_decimal(&self) -> Option<Decimal> {
        Decimal::from_f64_retain(self.size_reference_quantity)
            .filter(|value| *value > Decimal::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HeatmapConfig;

    #[test]
    fn the_default_bubble_never_hollows_a_print_or_smears_the_book() {
        let bubbles = BubbleStyle::default();
        assert!(
            !bubbles.hollow_small_buys,
            "a small print is a solid disc: hollowing it spends the disc's own area \
             to say something the luminance gap and the side nudge already say"
        );
        assert_eq!(
            bubbles.trail_length, 0.0,
            "the trail painted over the strip of heat map that answers the question \
             it raised — whether the level refilled"
        );
        assert!(
            !bubbles.show_impact_ring,
            "the crown already says the print ate; a closed ring on top of it \
             restates the fact in the one shape that blurs the disc's own edge"
        );
    }

    #[test]
    fn the_default_radii_are_rungs_of_one_golden_ladder() {
        let bubbles = BubbleStyle::default();
        // The rungs really are successive powers of φ, not four numbers that
        // merely look related.
        for (power, inverse) in [
            (1, INV_PHI),
            (2, INV_PHI_2),
            (3, INV_PHI_3),
            (4, INV_PHI_3 / PHI),
        ] {
            assert!(
                (inverse * PHI.powi(power) - 1.0).abs() < 1e-5,
                "1/φ^{power} = {inverse} is not the reciprocal of φ^{power}"
            );
        }
        // The defaults are those rungs rounded to the precision the presets
        // file stores, so the tolerance is that rounding step and nothing
        // looser: this is what stops a literal from quietly becoming a number
        // nobody can derive.
        let tolerance = 0.5 * 10_f32.powi(-SERIALIZED_FLOAT_PLACES);
        for (label, actual, expected) in [
            (
                "min radius",
                bubbles.min_radius,
                bubbles.max_radius * INV_PHI_3 / PHI,
            ),
            (
                "detail radius",
                bubbles.detail_min_radius,
                bubbles.max_radius * INV_PHI_3,
            ),
            (
                "readable radius",
                bubbles.readable_min_radius,
                bubbles.max_radius * INV_PHI_2,
            ),
            ("front length scale", bubbles.front_length_scale, INV_PHI),
        ] {
            assert!(
                (actual - expected).abs() <= tolerance,
                "{label} {actual} is not the φ rung {expected} at file precision"
            );
        }
        assert!(bubbles.min_radius < bubbles.detail_min_radius);
        assert!(bubbles.detail_min_radius < bubbles.readable_min_radius);
        assert!(bubbles.readable_min_radius < bubbles.max_radius);
    }

    #[test]
    fn a_preset_written_before_the_crown_still_loads_and_gains_it() {
        // Exactly the shape every shipped preset had before this change: the
        // old boolean switch, and no `consumption_mark` key at all.
        let legacy = "
            min_radius = 2.0
            max_radius = 15.0
            show_consumption_front = true
            front_width = 3.0
            front_length_scale = 2.1
            hollow_small_buys = true
        ";
        let style: BubbleStyle = toml::from_str(legacy).expect("a legacy preset still parses");
        assert_eq!(style.max_radius, 15.0, "its own values survive");
        assert_eq!(
            style.viewport_scale, None,
            "old presets retain their size policy"
        );
        assert_eq!(style.front_width, 3.0);
        assert!(
            style.hollow_small_buys,
            "a preset that asked for hollow buys keeps them"
        );
        assert_eq!(
            style.consumption_mark,
            ConsumptionMark::Crown,
            "the key it never carried takes the new default"
        );
    }

    #[test]
    fn viewport_scale_round_trips_without_rewriting_legacy_presets() {
        let mut style = BubbleStyle::default();
        let old = toml::to_string(&style).unwrap();
        assert!(!old.contains("viewport_scale"));
        style.viewport_scale = Some(super::super::ViewportBubbleScale {
            x_units_per_pixel: 200.0,
            price_units_per_pixel: 1.0,
        });
        let encoded = toml::to_string(&style).unwrap();
        assert_eq!(toml::from_str::<BubbleStyle>(&encoded).unwrap(), style);
        style.viewport_scale.as_mut().unwrap().price_units_per_pixel = 0.0;
        style.sanitize();
        assert_eq!(style.viewport_scale, None);
        assert_eq!(toml::to_string(&style).unwrap(), old);
    }

    #[test]
    fn sphere_fields_sanitize_and_round_trip_through_toml() {
        let mut style = BubbleStyle {
            render_mode: BubbleRenderMode::Sphere,
            sphere_shading: f32::NAN,
            sphere_highlight: 7.0,
            ..BubbleStyle::default()
        };
        style.sanitize();
        assert_eq!(style.render_mode, BubbleRenderMode::Sphere);
        assert_eq!(style.sphere_shading, DEFAULT_SPHERE_SHADING);
        assert_eq!(style.sphere_highlight, 1.0);

        let text = toml::to_string(&style).expect("serialize");
        assert!(text.contains("render_mode = \"sphere\""));
        let parsed: BubbleStyle = toml::from_str(&text).expect("parse");
        assert_eq!(parsed, style);

        // A presets file that predates the mode adopts the shipped default,
        // which is now the shaded sphere: it is what keeps piled bubbles
        // countable where their rims coincide.
        let old: BubbleStyle = toml::from_str("max_radius = 30.0").expect("parse old file");
        assert_eq!(old.render_mode, BubbleRenderMode::Sphere);
        assert_eq!(old.max_radius, 30.0);
    }

    #[test]
    fn bubble_style_sanitizes_invalid_geometry() {
        let mut style = BubbleStyle {
            min_radius: f32::NAN,
            max_radius: -3.0,
            opacity: 12.0,
            front_width: 0.0,
            trail_length: f32::INFINITY,
            side_offset: -5.0,
            min_quantity: -1.0,
            size_reference_quantity: 0.0,
            ..BubbleStyle::default()
        };
        style.sanitize();
        assert_eq!(style.min_radius, DEFAULT_BUBBLE_MIN_RADIUS);
        assert!(style.max_radius >= style.min_radius);
        assert_eq!(style.opacity, 1.0);
        assert_eq!(style.front_width, 0.5);
        assert_eq!(style.trail_length, 0.0);
        assert_eq!(style.side_offset, 0.0);
        assert_eq!(style.min_quantity, 0.0);
        assert_eq!(style.size_reference_quantity, 100.0);
    }

    #[test]
    fn bubble_style_round_trips_through_toml() {
        // Presets are stored as TOML, so an unserializable field (a bare
        // `None`, say) would break saving at runtime instead of at build time.
        let style = BubbleStyle {
            buy_color: Some([1, 2, 3]),
            size_reference: BubbleSizeReference::Fixed,
            min_quantity: 2.5,
            ..BubbleStyle::default()
        };
        let text = toml::to_string(&style).expect("serialize");
        let parsed: BubbleStyle = toml::from_str(&text).expect("parse");
        assert_eq!(parsed, style);
        assert!(!text.contains("sell_color"), "absent overrides stay absent");

        // A partial document keeps every untouched field at its default.
        let partial: BubbleStyle = toml::from_str("max_radius = 30.0").expect("parse partial");
        assert_eq!(partial.max_radius, 30.0);
        assert_eq!(partial.min_radius, BubbleStyle::default().min_radius);
    }

    #[test]
    fn bubble_defaults_separate_the_two_sides_and_stay_bounded() {
        let bubbles = HeatmapConfig::default().bubbles;
        assert!(bubbles.max_radius > bubbles.min_radius);
        assert!(
            bubbles.side_offset > 0.0,
            "buy and sell must not stack on the same row by default"
        );
        assert_eq!(bubbles.consumption_mark, ConsumptionMark::Crown);
        assert_eq!(bubbles.size_reference, BubbleSizeReference::VisibleP99);
        assert_eq!(bubbles.min_quantity, 0.0, "nothing is hidden by default");
        assert_eq!(bubbles.min_quantity_decimal(), None);
        assert_eq!(bubbles.render_mode, BubbleRenderMode::Sphere);
        assert!((0.0..=1.0).contains(&bubbles.sphere_shading));
        assert!((0.0..=1.0).contains(&bubbles.sphere_highlight));
    }

    /// Area, not radius, follows the normalized quantity above the floor.
    #[test]
    fn bubble_area_above_the_floor_tracks_normalized_quantity() {
        let area = |size| bubble_radius(size, 3.0, 13.0).powi(2) - 9.0;
        assert!((area(0.5) / area(1.0) - 0.25).abs() < 1e-5);
    }

    /// The nudge names a book side: buys toward the ask, sells toward the
    /// bid, equal and opposite, and mirrored on an upside-down chart.
    #[test]
    fn the_side_nudge_is_equal_opposite_and_mirrors_upside_down() {
        assert_eq!(side_offset_y(AggressorSide::Buy, 4.0, false), -4.0);
        assert_eq!(side_offset_y(AggressorSide::Sell, 4.0, false), 4.0);
        assert_eq!(side_offset_y(AggressorSide::Buy, 0.0, false), 0.0);
        assert_eq!(side_offset_y(AggressorSide::Buy, 4.0, true), 4.0);
        assert_eq!(side_offset_y(AggressorSide::Sell, 4.0, true), -4.0);
    }

    /// A print at the dust threshold is drawn exactly on the readability
    /// floor; with no reference, or no floor above the minimum, nothing is dust.
    #[test]
    fn the_dust_threshold_lands_on_the_readability_floor() {
        use rust_decimal::prelude::ToPrimitive as _;
        let style = BubbleStyle::default();
        let reference = Decimal::from(400);
        let dust = style
            .dust_quantity(reference)
            .expect("a floor above the minimum");
        let size = (dust / reference).to_f32().unwrap().sqrt();
        let radius = bubble_radius(size, style.min_radius, style.max_radius);
        assert!(
            (radius - style.readable_min_radius).abs() < 1e-3,
            "{radius}"
        );
        assert_eq!(style.dust_quantity(Decimal::ZERO), None);
        let flat = BubbleStyle {
            readable_min_radius: 0.0,
            ..BubbleStyle::default()
        };
        assert_eq!(flat.dust_quantity(reference), None);
    }
}
