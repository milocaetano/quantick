//! CMD entry: the modifier-and-click order the chart takes without a form.
//!
//! Holding the configured modifier turns the pointer into an order. The
//! preview and the press read the same [`CmdPreview`], so what the trader was
//! shown is what the venue is told. The rules live here; the host reads the
//! keys and paints the line.

use quantick_engine::Side;
use quantick_trading::{Bracket, EntryKind};
use rust_decimal::Decimal;

use super::geometry::{Bounds, Point, TAG_HEIGHT_PX, clamp_tag_center};
use crate::state::PaperState;

/// Shortest cmd-trading preview line, so a pointer near the right edge still gets one.
pub const CMD_LINE_MIN_PX: f32 = 120.0;
/// The preview label's fixed width: paint and press share this exact rect.
pub const CMD_LABEL_WIDTH_PX: f32 = 116.0;
/// Clear space between the pointer and the label riding beside it, so the
/// label never sits under its own crosshair.
pub const CMD_LABEL_CURSOR_GAP_PX: f32 = 14.0;

/// A modifier key the cmd-trading gesture can bind to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdModifier {
    Shift,
    Ctrl,
    Alt,
}
impl CmdModifier {
    /// Every binding the selectors offer.
    pub const ALL: [Self; 3] = [Self::Shift, Self::Ctrl, Self::Alt];

    /// Stable token for the state file.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shift => "shift",
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
        }
    }

    /// The inverse of [`Self::as_str`]; unknown tokens are refused.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "shift" => Some(Self::Shift),
            "ctrl" => Some(Self::Ctrl),
            "alt" => Some(Self::Alt),
            _ => None,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Shift => "Shift",
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
        }
    }

    /// Whether this modifier is among the held keys. `Ctrl` reads the platform
    /// command key on every OS.
    #[must_use]
    pub fn is_down(self, keys: HeldKeys) -> bool {
        match self {
            Self::Shift => keys.shift,
            Self::Ctrl => keys.command,
            Self::Alt => keys.alt,
        }
    }
}

/// The modifier keys held this frame, as the window reported them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HeldKeys {
    pub shift: bool,
    /// The platform command key: Ctrl, or ⌘ on a Mac.
    pub command: bool,
    pub alt: bool,
}

/// Which entry kind the aim places.
///
/// At any price exactly one *resting* kind is valid (a buy above the market
/// can only stop in, below it only wait at a limit). This states **which order
/// you came to place**, so the aim shows nothing rather than quietly handing
/// you the other kind when the mark has moved across your level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CmdEntryKind {
    /// Whichever kind can rest at the aimed price — the mark decides.
    #[default]
    Auto,
    /// Only a limit. Where a limit cannot rest, the aim stands down.
    Limit,
    /// Only a stop. Where a stop cannot arm, the aim stands down.
    Stop,
}
impl CmdEntryKind {
    /// Every choice the selector offers.
    pub const ALL: [Self; 3] = [Self::Auto, Self::Limit, Self::Stop];

    /// Stable token for the state file.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Limit => "limit",
            Self::Stop => "stop",
        }
    }

    /// The inverse of [`Self::as_str`]; unknown tokens are refused.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "auto" => Some(Self::Auto),
            "limit" => Some(Self::Limit),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }

    /// Display label for the selector: the same words as [`Self::as_str`] today;
    /// give this its own `match` the day the label and the token should differ.
    #[must_use]
    pub fn label(self) -> &'static str {
        self.as_str()
    }
}

/// Cmd trading: hold a key over the chart and a dashed line shows where the
/// order will rest, with a label beside the cursor; the click places it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CmdTradingSettings {
    pub enabled: bool,
    pub buy: CmdModifier,
    pub sell: CmdModifier,
    /// Which entry kind the aim places; see [`CmdEntryKind`].
    pub kind: CmdEntryKind,
}
impl CmdTradingSettings {
    /// The settings the sidecar remembers, defaulting wherever it is silent or unknown.
    #[must_use]
    pub fn from_state(state: &PaperState) -> Self {
        let defaults = Self::default();
        Self {
            enabled: state.cmd_trading_enabled.unwrap_or(defaults.enabled),
            buy: state
                .cmd_buy_modifier
                .as_deref()
                .and_then(CmdModifier::parse)
                .unwrap_or(defaults.buy),
            sell: state
                .cmd_sell_modifier
                .as_deref()
                .and_then(CmdModifier::parse)
                .unwrap_or(defaults.sell),
            kind: state
                .cmd_entry_kind
                .as_deref()
                .and_then(CmdEntryKind::parse)
                .unwrap_or(defaults.kind),
        }
    }

    /// What the settings block says under itself while the gesture is on: where
    /// a stated kind may aim, and the keys - or why they do nothing. Said there,
    /// not in a tooltip a newcomer never hovers.
    #[must_use]
    pub fn guidance(&self) -> Vec<CmdGuidance> {
        let mut lines = Vec::new();
        if !self.enabled {
            return lines;
        }
        if self.kind != CmdEntryKind::Auto {
            // A stated kind rests on one side of the market only, so the aim is
            // silent on the other half of the chart.
            lines.push(CmdGuidance {
                text: format!(
                    "the aim shows only where a {} can rest: {} the market",
                    self.kind.label(),
                    if self.kind == CmdEntryKind::Limit {
                        "below it to buy, above it to sell"
                    } else {
                        "above it to buy, below it to sell"
                    },
                ),
                warn: false,
            });
        }
        lines.push(if self.buy == self.sell {
            CmdGuidance {
                text: "buy and sell share a key - the gesture stays hidden until they differ"
                    .to_owned(),
                warn: true,
            }
        } else {
            CmdGuidance {
                text: format!(
                    "hold {} over the chart to buy, {} to sell - the dashed line shows \
                     where, and the click places it. Roll the wheel while holding to walk \
                     a stop and target out from the aim; roll back to zero, or press the \
                     wheel, to leave the aim as it was",
                    self.buy.label(),
                    self.sell.label(),
                ),
                warn: false,
            }
        });
        lines
    }

    /// The side the held keys aim; `None` when neither or both bindings are held.
    #[must_use]
    pub fn aimed_side(&self, keys: HeldKeys) -> Option<Side> {
        match (self.buy.is_down(keys), self.sell.is_down(keys)) {
            (true, false) => Some(Side::Buy),
            (false, true) => Some(Side::Sell),
            _ => None,
        }
    }
}

/// One line the cmd-trading block says; `warn` marks a setting that leaves the
/// gesture dead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CmdGuidance {
    pub text: String,
    pub warn: bool,
}

impl Default for CmdTradingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            buy: CmdModifier::Shift,
            sell: CmdModifier::Alt,
            // Auto is right at almost every price.
            kind: CmdEntryKind::Auto,
        }
    }
}

/// The kind the aim places at `price`, or `None` where nothing may rest there.
///
/// [`CmdEntryKind::Auto`] reads the market: above the mark a buy stops in,
/// below it a buy waits at a limit; a sell mirrors. On the mark exactly,
/// nothing can rest (it would fill on the next print).
///
/// A stated kind is honoured only where it is valid: returning `None` instead
/// of substituting the other kind keeps the label from advertising an order
/// the press will not make.
#[must_use]
pub fn resolve_cmd_kind(
    choice: CmdEntryKind,
    side: Side,
    price: Decimal,
    mark: Decimal,
) -> Option<EntryKind> {
    let available = match (price > mark, price < mark, side) {
        (true, _, Side::Buy) | (_, true, Side::Sell) => EntryKind::Stop,
        (true, _, Side::Sell) | (_, true, Side::Buy) => EntryKind::Limit,
        _ => return None,
    };
    match choice {
        CmdEntryKind::Auto => Some(available),
        CmdEntryKind::Limit => (available == EntryKind::Limit).then_some(EntryKind::Limit),
        CmdEntryKind::Stop => (available == EntryKind::Stop).then_some(EntryKind::Stop),
    }
}

/// The frame's cmd-trading preview: computed by the desk's input pass,
/// painted by the host, clicked through the same geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmdPreview {
    pub side: Side,
    pub kind: EntryKind,
    /// Snapped price, for the label and the gutter chip.
    pub price: Decimal,
    /// The aim's raw price: a click hands it to `place_resting`, which snaps itself.
    pub raw_price: f64,
    /// Where the aim rides: x is the hand's, y the row of [`Self::raw_price`],
    /// which leaves the hand's when the axis moves under it.
    pub pointer: Point,
    /// It was priced on the tape's axis, so it paints on the tape's scale.
    pub tape: bool,
    /// This aim was invented by the capture hook, not by a held key: it paints
    /// for the screenshot and never places, so a stray click writes no orders.
    pub forced: bool,
    /// The protection this order would carry: a strategy's ladder, the ruler's
    /// pair, or the ticket's offsets; empty when it would rest bare. Computed
    /// once, painted and placed alike, so preview and order never disagree.
    pub bracket: Bracket,
    /// The size this click would send (risk per trade's, else the typed field;
    /// `None` while it does not parse), read by both the label and the legs' worth.
    pub quantity: Option<Decimal>,
    /// How many ticks the ruler stands at; zero means it is not in use.
    pub ruler_ticks: u32,
}

/// The `QUANTICK_CMD_PREVIEW` hook, parsed: which side to aim and, when
/// stated, where along the band to park the virtual pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmdPreviewForce {
    pub side: Side,
    /// 0.0 is the candles' band's left edge, 1.0 its right, or the whole
    /// plot's where that band has no room (see `ChartFrame::tag_band`);
    /// `None` leaves the pointer mid-band.
    pub x_fraction: Option<f32>,
}

impl CmdPreviewForce {
    /// `buy`, `sell`, `buy@0.15`. An unparseable fraction degrades to the
    /// mid-band park: a capture that paints nothing is the hardest failure to read.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let (side, fraction) = match value.split_once('@') {
            Some((side, fraction)) => (side, Some(fraction)),
            None => (value, None),
        };
        let side = match side.trim().to_ascii_lowercase().as_str() {
            "buy" => Side::Buy,
            "sell" => Side::Sell,
            _ => return None,
        };
        Some(Self {
            side,
            x_fraction: fraction
                .and_then(|text| text.trim().parse::<f32>().ok())
                // `"NaN"` and `"inf"` parse, and `clamp` passes NaN through,
                // which would paint nothing at all.
                .filter(|fraction: &f32| fraction.is_finite())
                .map(|fraction| fraction.clamp(0.0, 1.0)),
        })
    }
}

/// The cmd preview's geometry: the dashed line under the cursor out to the
/// right edge, and the clickable label beside (never under) the cursor: left
/// by preference, right when the left edge leaves no room. One function for
/// paint and press, so label and hit-test never disagree.
#[must_use]
pub fn cmd_preview_layout(band: Bounds, axis_x: f32, pointer: Point) -> (Point, Point, Bounds) {
    let need = CMD_LABEL_CURSOR_GAP_PX + CMD_LABEL_WIDTH_PX;
    let left = if pointer.x - band.left() >= need {
        pointer.x - need
    } else if band.right() - pointer.x >= need {
        pointer.x + CMD_LABEL_CURSOR_GAP_PX
    } else {
        // Narrower than label and gap on either side: it parks at the left
        // edge and the cursor may cross it (needs a band under 260 px).
        band.left()
    };
    let center_y = clamp_tag_center(pointer.y, band.top(), band.bottom());
    let half = TAG_HEIGHT_PX / 2.0;
    let label = Bounds::from_min_max(
        Point::new(left, center_y - half),
        Point::new(left + CMD_LABEL_WIDTH_PX, center_y + half),
    );
    // The line starts under the cursor, or further left near the edge,
    // so there is always a line to read.
    let start = Point::new(
        pointer
            .x
            .min(band.right() - CMD_LINE_MIN_PX)
            .max(band.left()),
        pointer.y,
    );
    // The line runs on past the band's right edge to the axis: it is a read,
    // not a control, and ties the aim to its price on the gutter.
    (
        start,
        Point::new(axis_x.max(band.right()), pointer.y),
        label,
    )
}
