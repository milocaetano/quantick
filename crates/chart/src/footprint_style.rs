//! The footprint styles: the registry of how a bar's ladder is drawn, its candle
//! treatment and plate. Headless; `stores` re-exports it beside the tunables.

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
