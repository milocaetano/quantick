//! The footprint styles and the resolved tunables the layer reads: the registry of how
//! a bar's ladder is drawn, its candle treatment and plate. Headless; `stores`
//! re-exports it beside the persisted document.

use rust_decimal::Decimal;

/// How a bar's ladder is drawn.
///
/// The layer's **registry**: everything the app needs to know about a style is a
/// method here. The panel iterates [`FootprintStyle::ALL`], files and the env hook
/// read [`FootprintStyle::id`], so every style is reachable by TOML, hook and click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootprintStyle {
    /// The default: total-volume profile on the right, a delta bar per row on the
    /// left colored by the winning side, delta numbers at deep zoom, yellow POC line.
    Split,
    /// The classic sell|buy ladder: two number columns per row.
    Ladder,
    /// Both sides at absolute size, no digits: two mirrored bars per row on one
    /// scale (400×380 and 40×20 share a delta and are not the same market).
    BidAsk,
    /// Each bar in its own boxed ladder, three columns per row (`bid | ask | total`),
    /// the cell tinted by its volume, the candle beside the box rather than behind it.
    Cluster,
    /// Not a look of its own: the richest reading the zoom can pay for, picked again
    /// every frame. Picking a concrete style pins it.
    Auto,
}

/// How the candle itself is treated while a style draws inside or beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandleTreatment {
    /// The ladder lives *inside* the candle, so the body fades to an outline as the
    /// zoom crosses into detail.
    Fade,
    /// The ladder lives in its own box; the candle steps aside into a lane at the
    /// left of the slot and nothing fades.
    Sidebar,
}

/// Width of the lane a [`CandleTreatment::Sidebar`] candle keeps, in pixels: body,
/// wick and a hair of air. Narrower reads as a scratch, not a candle.
pub const CANDLE_LANE_PX: f32 = 13.0;
/// Air between one bar's content and the next, in pixels. A
/// [`CandleTreatment::Sidebar`] style ignores the candle body fraction: the candle
/// is out of the box, so only neighbours need air.
pub const SLOT_GAP_PX: f32 = 5.0;

impl CandleTreatment {
    /// How much of the slot's left side the candle claims before the content. Zero
    /// while the candle is *behind* the content.
    #[must_use]
    pub fn content_inset(self) -> f32 {
        match self {
            Self::Fade => 0.0,
            Self::Sidebar => CANDLE_LANE_PX,
        }
    }

    /// Half the content width for a slot `candle_width` wide: `Fade` uses the body
    /// half-width (content must not outgrow the candle); `Sidebar` the slot less one gap.
    #[must_use]
    pub fn content_half_width(self, candle_width: f32, body_half_width: f32) -> f32 {
        match self {
            Self::Fade => body_half_width,
            Self::Sidebar => ((candle_width - SLOT_GAP_PX) / 2.0).max(body_half_width),
        }
    }
}

/// What a style paints under its own content before drawing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StylePlate {
    /// The canvas colour at partial strength: the layer owns its interior, the map
    /// stays visible between candles.
    Backdrop,
    /// The full casing. Digits have no geometric fallback, so their floor is constant.
    Casing,
}

impl FootprintStyle {
    /// Every style, in panel order: the shape styles first, then the number styles.
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Split,
        Self::BidAsk,
        Self::Ladder,
        Self::Cluster,
    ];

    /// The concrete styles `Auto` walks, richest first; the first that fits wins.
    pub const AUTO_CHAIN: [Self; 3] = [Self::Cluster, Self::Ladder, Self::Split];

    /// The token stored in files and accepted by `QUANTICK_FOOTPRINT_STYLE`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Split => "split",
            Self::Ladder => "ladder",
            Self::BidAsk => "bidask",
            Self::Cluster => "cluster",
            Self::Auto => "auto",
        }
    }

    /// The name on the panel's selector: what the columns *are*.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Split => "profile",
            Self::Ladder => "sell|buy",
            Self::BidAsk => "both sides",
            Self::Cluster => "cluster",
            Self::Auto => "auto",
        }
    }

    /// The hover that teaches the style to a newcomer.
    #[must_use]
    pub fn hover(self) -> &'static str {
        match self {
            Self::Split => {
                "volume profile on the right, the winning side's delta bar on \
                 the left — the reference look, and the default"
            }
            Self::Ladder => "the classic footprint ladder: sell and buy quantities per row",
            Self::BidAsk => {
                "both sides at their real size, no digits: two mirrored bars \
                 per row on one scale. Reads at zooms where numbers cannot fit"
            }
            Self::Cluster => {
                "each bar in its own boxed ladder — bid, ask and the row total, \
                 the cell shaded by how much volume it holds. Needs the deepest \
                 zoom; falls back to \"both sides\" above it"
            }
            Self::Auto => {
                "let the zoom choose: cluster up close, sell|buy below that, \
                 the profile once digits stop fitting. One wheel walks the \
                 whole ladder, and the legend always names what it landed on"
            }
        }
    }

    /// How wide a candle must be before this style's deepest level fits its text, as
    /// a multiple of one quantity's typographic budget. Per style: the cluster writes
    /// three quantities where the ladder writes two.
    #[must_use]
    pub fn detailed_quantity_columns(self, cluster_show_total: bool) -> f32 {
        match self {
            // Neither draws a full digit ladder: split writes one delta, bidask none.
            Self::Split | Self::BidAsk => 2.0,
            Self::Ladder => 2.0,
            // The config flag, not a constant: turning the third column off must let the style
            // arrive at a shallower zoom.
            Self::Cluster if cluster_show_total => 3.0,
            Self::Cluster => 2.0,
            // Never asked at draw time (`Auto` resolves first); answers with the cheapest
            // link in its chain.
            Self::Auto => 2.0,
        }
    }

    /// See [`CandleTreatment`].
    #[must_use]
    pub fn candle_treatment(self) -> CandleTreatment {
        match self {
            Self::Split | Self::Ladder | Self::BidAsk | Self::Auto => CandleTreatment::Fade,
            Self::Cluster => CandleTreatment::Sidebar,
        }
    }

    /// See [`StylePlate`].
    #[must_use]
    pub fn plate(self) -> StylePlate {
        match self {
            // Geometry survives any background; a plate would only hide the map.
            Self::BidAsk | Self::Auto => StylePlate::Backdrop,
            Self::Split => StylePlate::Backdrop,
            Self::Ladder | Self::Cluster => StylePlate::Casing,
        }
    }

    /// Whether this style paints per-row cells the delta-number path draws.
    #[must_use]
    pub fn draws_own_rows(self) -> bool {
        matches!(self, Self::Split | Self::BidAsk | Self::Cluster)
    }

    /// The style this one falls back to when the zoom cannot pay for it, `None` when
    /// it is already the cheapest. The legend names both.
    #[must_use]
    pub fn fallback(self) -> Option<Self> {
        match self {
            Self::Cluster => Some(Self::BidAsk),
            _ => None,
        }
    }

    /// What the legend calls this style's deepest level: the columns named, so the
    /// numbers are never misread as prices.
    #[must_use]
    pub fn detailed_legend(self) -> &'static str {
        match self {
            Self::Split => "delta|volume",
            Self::Ladder => "sell|buy",
            Self::BidAsk => "both sides",
            Self::Cluster => "bid×ask|total",
            Self::Auto => "auto",
        }
    }

    /// The richest link in [`Self::AUTO_CHAIN`] that `fits` accepts, else the last
    /// (which needs no digits). The caller supplies the test: fitting is pixel
    /// arithmetic the render module owns.
    #[must_use]
    pub fn resolve_auto(self, fits: impl Fn(Self) -> bool) -> Self {
        if self != Self::Auto {
            return self;
        }
        Self::AUTO_CHAIN
            .into_iter()
            .find(|style| fits(*style))
            .unwrap_or(Self::AUTO_CHAIN[Self::AUTO_CHAIN.len() - 1])
    }

    /// Resolve a stored token. Unknown tokens are `None`, so a newer build's file
    /// keeps the default.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.id() == id)
    }
}

/// The resolved tunables the render layer reads every frame.
#[derive(Debug, Clone, PartialEq)]
pub struct FootprintConfig {
    pub style: FootprintStyle,
    /// Diagonal imbalance: one side must be at least this many times its diagonal
    /// neighbour.
    pub imbalance_ratio: Decimal,
    /// Absolute floor on the imbalance difference. `None` (default) is adaptive: the
    /// 60th percentile of per-row volume over the newest closed bars.
    pub imbalance_min_qty: Option<Decimal>,
    /// Consecutive same-side imbalances that make a stacked zone.
    pub stacked_count: usize,
    /// The thinnest a profile row may draw, in pixels, before display grouping merges
    /// rows; clamped to 2-10 px (under 2 px a band is moiré).
    pub profile_row_px: f32,
    /// The shortest a price row with numbers may draw, in pixels, before neighbouring
    /// prices merge. Detailed's floor; Compact keeps a pixel under it. Clamped to
    /// [`NUMBER_ROW_PX_RANGE`].
    pub number_row_px: f32,
    /// How early the ladder's levels arrive, as a multiplier on the candle width each
    /// needs: `1.0` is the typographic budget, below 1 earlier and tighter, above 1
    /// later. Marks never wait past their own floor. Clamped to [`DETAIL_SCALE_RANGE`].
    pub detail_scale: f32,
    /// The candle width, in pixels at a `detail_scale` of 1, at which Compact (one
    /// summary number per row) starts, in both zoom directions. Clamped to
    /// [`COMPACT_FROM_PX_RANGE`].
    pub compact_from_px: f32,
    /// The candle width, in pixels, at which the ladder's Detailed starts, in both zoom
    /// directions; wider styles keep their ratio to it. Clamped to
    /// [`DETAILED_FROM_PX_RANGE`].
    pub detailed_from_px: f32,
    pub show_poc: bool,
    /// The aggression ratio badges at a bar's extremes (Detailed level only).
    pub extreme_ratio_badge: bool,
    /// Badges below this ratio are suppressed: "1.0x" is the absence of aggression.
    pub badge_min_ratio: Decimal,
    /// The per-row numbers inside the candles. Off leaves bars, chips, POC and badges.
    pub show_numbers: bool,
    pub show_delta_totals: bool,
    /// The cluster style's third column, the row total. Off, the style arrives at
    /// the ladder's zoom (the total costs about a third more width).
    pub cluster_show_total: bool,
    /// The cluster style's raised-cell relief, at the deepest zoom only.
    pub cluster_bevel: bool,
}

impl Default for FootprintConfig {
    fn default() -> Self {
        Self {
            style: FootprintStyle::Split,
            imbalance_ratio: Decimal::from(3),
            imbalance_min_qty: None,
            stacked_count: 3,
            profile_row_px: 4.0,
            number_row_px: crate::footprint_lod::DETAILED_MIN_ROW,
            detail_scale: 1.0,
            compact_from_px: crate::footprint_lod::COMPACT_FROM_PX,
            detailed_from_px: crate::footprint_lod::DETAILED_FROM_PX,
            show_poc: true,
            extreme_ratio_badge: true,
            badge_min_ratio: Decimal::TWO,
            show_numbers: true,
            show_delta_totals: true,
            cluster_show_total: true,
            cluster_bevel: true,
        }
    }
}

impl FootprintConfig {
    /// The candle width in the floors' units: over `detail_scale`, taken as 1 when not
    /// positive so a bad value never unlocks every level.
    #[must_use]
    pub fn scaled_width(&self, candle_width: f32) -> f32 {
        if self.detail_scale > 0.0 {
            candle_width / self.detail_scale
        } else {
            candle_width
        }
    }

    #[must_use]
    pub fn row_floors(&self) -> crate::footprint_lod::RowFloors {
        crate::footprint_lod::RowFloors::new(self.profile_row_px, self.number_row_px)
    }

    /// Where Compact starts, in the floors' units: [`Self::effective_compact_from_px`],
    /// capped at the deepest zoom.
    #[must_use]
    pub fn compact_entry_width(&self) -> f32 {
        crate::footprint_lod::compact_entry_width(
            self.effective_compact_from_px(),
            self.detailed_from_px,
            self.detail_scale,
        )
    }

    /// The bounds `compact_from_px` may take: [`COMPACT_FROM_PX_RANGE`] cut at
    /// `detailed_from_px`. The settings slider offers exactly this range.
    #[must_use]
    pub fn compact_from_px_range(&self) -> std::ops::RangeInclusive<f32> {
        let start = *COMPACT_FROM_PX_RANGE.start();
        let end = COMPACT_FROM_PX_RANGE.end().min(self.detailed_from_px);
        start..=end.max(start)
    }

    /// The Compact entry the chart uses: `compact_from_px` ordered under
    /// `detailed_from_px`. The one ordering source; the store and saved file keep the
    /// trader's own value, so a Detailed edit passing below it never loses it.
    #[must_use]
    pub fn effective_compact_from_px(&self) -> f32 {
        let range = self.compact_from_px_range();
        self.compact_from_px.clamp(*range.start(), *range.end())
    }

    /// The on-screen candle width, in pixels, by which a fading body is gone: the
    /// Detailed entry stretched by `detail_scale`, so the fade ends where numbers arrive.
    #[must_use]
    pub fn body_fade_end_px(&self) -> f32 {
        use crate::footprint_lod::{DETAILED_MIN_WIDTH, detailed_entry_width};
        let scale = self.detail_scale.max(1e-3);
        detailed_entry_width(DETAILED_MIN_WIDTH, self.detailed_from_px, scale) * scale
    }
}

/// The bounds [`FootprintConfig::profile_row_px`] is clamped to.
pub const PROFILE_ROW_PX_RANGE: std::ops::RangeInclusive<f32> = 2.0..=10.0;

/// The bounds [`FootprintConfig::number_row_px`] is clamped to. The low end keeps
/// Compact's floor above the ladder's 7 px font; past 16 px numbers stop being
/// per price.
pub const NUMBER_ROW_PX_RANGE: std::ops::RangeInclusive<f32> = 9.0..=16.0;

/// The bounds [`FootprintConfig::detail_scale`] is clamped to. Under 0.8 digits
/// smear; a level that would wait past the deepest zoom arrives there instead
/// (`footprint_lod::detailed_entry_width`).
pub const DETAIL_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.8..=6.0;

/// The bounds [`FootprintConfig::compact_from_px`] is clamped to. The low end sits
/// under the one-number floor (33 px) for a trader who accepts touching digits.
pub const COMPACT_FROM_PX_RANGE: std::ops::RangeInclusive<f32> = 24.0..=160.0;

/// The bounds [`FootprintConfig::detailed_from_px`] is clamped to. The low end is
/// the ladder's two-number floor rounded up to a whole pixel: the full ladder is
/// never offered at a width its text does not fit.
pub const DETAILED_FROM_PX_RANGE: std::ops::RangeInclusive<f32> =
    crate::footprint_lod::DETAILED_MIN_WIDTH.ceil()..=240.0;
