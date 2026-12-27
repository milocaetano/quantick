//! How a simulated number, a side and a journal folder are spelled.
//!
//! The words every paper surface shares, so the chart and the journal can never
//! spell the same number two ways.
//!
//! Presentation only: nothing here holds state or reads a clock.

use quantick_engine::Side;
use quantick_engine::display::{DISPLAY_DECIMALS, display_decimal, round_for_display};
use quantick_trading::{ClosedTrade, EntryKind, OrderRole};
use rust_decimal::Decimal;

/// The open position, read-only, as every chrome surface reports it — the
/// HUD, the dock badge and the status cell all describe the same trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionSummary {
    pub side: Side,
    /// Contracts/units held.
    pub quantity: Decimal,
    pub avg_price: Decimal,
    /// Open profit at the current mark; `None` before any mark exists.
    pub open_points: Option<Decimal>,
    /// The protective stop over the whole position, `None` without one;
    /// a ladder's rung stops are not it.
    pub stop_loss: Option<Decimal>,
    /// The profit target over the whole position; see `stop_loss`.
    pub take_profit: Option<Decimal>,
    /// Whether exits are split into rungs, each its own working stop and
    /// target, besides any whole level above.
    pub laddered: bool,
    /// The broker's account cannot be read now: this is what it said last.
    pub last_read: bool,
}

/// `LONG`/`SHORT` — shared with the HUD so every surface uses one register.
pub fn position_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "LONG",
        Side::Sell => "SHORT",
    }
}

/// `BUY`/`SELL` — the register an entry button and an order tag speak.
pub fn side_word_upper(side: Side) -> &'static str {
    match side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    }
}

/// The order kind in a sentence: `market`, `limit`, `stop`.
pub fn kind_word(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Market => "market",
        EntryKind::Limit => "limit",
        EntryKind::Stop => "stop",
    }
}

/// The aim's words before the click: `BUY limit 1`, led by the route's
/// word on a broker (`REAL BUY limit 1`) so a held key never aims at a
/// broker account without saying so. `?` while the size does not parse.
#[must_use]
pub fn aim_label(
    route: crate::route::Route,
    side: Side,
    kind: EntryKind,
    quantity: Option<Decimal>,
) -> String {
    let quantity = quantity.map_or_else(|| "?".to_owned(), display_decimal);
    let words = format!("{} {} {quantity}", side_word_upper(side), kind_word(kind));
    if route.is_broker() {
        format!("{} {words}", route.word())
    } else {
        words
    }
}

/// Three-letter order kind for the compact chart tags (`LMT`, `STP`, `MKT`).
pub fn kind_short(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Market => "MKT",
        EntryKind::Limit => "LMT",
        EntryKind::Stop => "STP",
    }
}

/// What a working order calls itself in its tag: an entry its side and kind, a
/// protective leg its job ("SELL LMT" over a long lies about what it waits for).
pub fn order_line_name(order: &quantick_trading::Order) -> String {
    match order.role {
        OrderRole::Entry => format!("{} {}", side_word_upper(order.side), kind_short(order.kind)),
        OrderRole::StopLoss => "SL".to_owned(),
        OrderRole::TakeProfit => "TP".to_owned(),
    }
}

/// More decimals than any market's tick has: a price that runs past them came
/// out of a division.
const LONGEST_TICK_DECIMALS: u32 = 12;

/// From here up a market's tick needs no more than [`DISPLAY_DECIMALS`]: a
/// longer price there is an average.
const COARSE_TICK_PRICE: Decimal = Decimal::ONE_THOUSAND;

/// How one market's prices are written, in the decimals of its price axis;
/// none until the account hears them ([`crate::PaperAccount::prices`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Prices {
    pub decimals: u32,
}

impl Prices {
    /// The decimals closed `trades` of one market show in their own prices,
    /// for a list no price axis speaks for. A price past any tick of its size
    /// is an average and is left out; up to [`DISPLAY_DECIMALS`] fills no zeros.
    #[must_use]
    pub fn of_trades<'t>(trades: impl IntoIterator<Item = &'t ClosedTrade>) -> Self {
        let decimals = (trades.into_iter())
            .flat_map(|trade| [trade.entry_price, trade.exit_price])
            .filter(|price| price.abs() < COARSE_TICK_PRICE)
            .map(|price| price.normalize().scale())
            .filter(|scale| (DISPLAY_DECIMALS + 1..=LONGEST_TICK_DECIMALS).contains(scale))
            .max()
            .unwrap_or_default();
        Self { decimals }
    }

    /// The price of an order, a stop or a target: no digit is cut, and it is
    /// filled to the market's decimals. A level set from a position's average
    /// (a break-even stop) can repeat for ever, and is written as an average.
    #[must_use]
    pub fn order(self, price: Decimal) -> String {
        let price = price.normalize();
        if price.scale() > LONGEST_TICK_DECIMALS.max(self.decimals) {
            return self.average(price);
        }
        self.filled(price)
    }

    /// A price on the axis, which is cut for the market's own prices: one
    /// between two ticks rounds to the market's decimals there, and is written
    /// in full on its tag.
    #[must_use]
    pub fn axis(self, price: Decimal) -> String {
        self.filled(price.round_dp(self.decimals))
    }

    fn filled(self, price: Decimal) -> String {
        let mut price = price.normalize();
        if price.scale() < self.decimals {
            price.rescale(self.decimals);
        }
        price.to_string()
    }

    /// A price that was computed, not placed (a position's average, a lock's
    /// mark). It can run past any tick, so it rounds to the market's decimals,
    /// or to [`DISPLAY_DECIMALS`] where the market has fewer; a price that
    /// would erase keeps its first digits.
    #[must_use]
    pub fn average(self, price: Decimal) -> String {
        let rounded = price.round_dp(self.decimals.max(DISPLAY_DECIMALS));
        self.filled(if rounded.is_zero() {
            round_for_display(price)
        } else {
            rounded
        })
    }
}

/// A working order's in-plot tag. Resting, the pill says what waits there
/// (`BUY LMT 1`): the price is the gutter chip's, and the plate's number only
/// matters once the trader means to act on it, so both wait for the open form
/// (`#1 BUY LMT 1 @ 95`), which also says where the order cancels itself.
#[must_use]
pub fn order_tag_text(
    order: &quantick_trading::Order,
    plate: u64,
    shown: Decimal,
    expanded: bool,
    prices: Prices,
) -> String {
    let name = order_line_name(order);
    if !expanded {
        return format!("{name} {}", display_decimal(order.quantity));
    }
    format!(
        "#{plate} {name} {} @ {}{}",
        display_decimal(order.quantity),
        prices.order(shown),
        cancels(order, prices),
    )
}

/// A working order's row in the dock: kind, size and price (`LMT 1 @ 95`).
#[must_use]
pub fn order_row_text(order: &quantick_trading::Order, prices: Prices) -> String {
    format!(
        "{} {} @ {}{}",
        kind_short(order.kind),
        display_decimal(order.quantity),
        (order.price).map_or_else(String::new, |price| prices.order(price)),
        cancels(order, prices),
    )
}

/// The self-cancel level an order carries (` · cancels @ 105`), empty without
/// one: an order that can vanish on its own never does so unannounced.
fn cancels(order: &quantick_trading::Order, prices: Prices) -> String {
    order.cancel_at.map_or_else(String::new, |cancel| {
        format!(" · cancels @ {}", prices.order(cancel))
    })
}

/// One ladder rung's tag: the leg, its level, the slice it closes and that
/// slice's worth at the level, measured from `reference` for a `side` trade
/// (`TP 99 · 1 · +4 pts × 1`).
#[must_use]
pub fn rung_tag_text(
    leg: crate::account::Leg,
    side: Side,
    reference: Decimal,
    shown: Decimal,
    share: Decimal,
    pnl: crate::pnl::SymbolPnl<'_>,
    prices: Prices,
) -> String {
    let points = quantick_trading::signed_points(side, reference, shown, share);
    format!(
        "{} {} · {} · {}",
        leg.word(),
        prices.order(shown),
        display_decimal(share),
        pnl.reader.compact(pnl.symbol, points, share),
    )
}

/// [`display_decimal`] under its older name, kept only for the `account`,
/// `account::venues` and `trading_lock` callers.
pub fn fmt_decimal(value: Decimal) -> String {
    display_decimal(value)
}

/// Exact value, trailing zeros stripped — for the journal and its exports,
/// which are the source of truth and never round.
pub fn fmt_exact(value: Decimal) -> String {
    value.normalize().to_string()
}

/// Signed points: an explicit `+` on gains so a green `12` can never be
/// misread as a count.
pub fn fmt_signed_points(value: Decimal) -> String {
    if value > Decimal::ZERO {
        format!("+{}", display_decimal(value))
    } else {
        display_decimal(value)
    }
}

/// Signed points short enough for a calendar day cell: whole points cut
/// toward zero, then whole thousands (`k`) from five digits and whole
/// millions (`M`) from seven — `+1250.50` reads `+1250`, `-12480` reads
/// `-12k`. A figure never claims more than came; the exact net stays in
/// the cell's hover.
pub fn fmt_compact_signed_points(value: Decimal) -> String {
    let whole = value.trunc();
    let magnitude = whole.abs();
    let (figure, suffix) = if magnitude >= Decimal::from(1_000_000) {
        (whole / Decimal::from(1_000_000), "M")
    } else if magnitude >= Decimal::from(10_000) {
        (whole / Decimal::from(1_000), "k")
    } else {
        (whole, "")
    };
    let figure = figure.trunc().normalize();
    if figure.is_zero() {
        return "0".to_owned();
    }
    let sign = if figure > Decimal::ZERO { "+" } else { "" };
    format!("{sign}{figure}{suffix}")
}

/// The value of `word` when it is a signed figure (`+24.77`, `-3`), the only
/// words a financial text writes in an outcome ink.
pub fn signed_figure(word: &str) -> Option<Decimal> {
    let word = word.trim();
    word.starts_with(['+', '-'])
        .then(|| word.parse().ok())
        .flatten()
}

/// Why a trade ended, in words: its stored token with spaces (`take profit`).
#[must_use]
pub fn exit_reason_word(reason: quantick_trading::ExitReason) -> String {
    reason.as_str().replace('_', " ")
}

/// Where the open position's entry price sits against the visible price window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryDrift {
    OnScreen,
    /// The entry price is above the window's top edge.
    Above,
    /// The entry price is below the window's bottom edge.
    Below,
}

/// Classify the entry line's screen row against the pane's edges.
#[must_use]
pub fn entry_drift(entry_y: f32, top: f32, bottom: f32) -> EntryDrift {
    if entry_y < top {
        EntryDrift::Above
    } else if entry_y > bottom {
        EntryDrift::Below
    } else {
        EntryDrift::OnScreen
    }
}

/// The HUD caret row's words, `None` while the entry line is on screen; the
/// painter leads them with the arrow glyph.
#[must_use]
pub fn caret_text(summary: &PositionSummary, drift: EntryDrift, prices: Prices) -> Option<String> {
    let word = match drift {
        EntryDrift::OnScreen => return None,
        EntryDrift::Above => "above",
        EntryDrift::Below => "below",
    };
    Some(format!(
        "entry {} {word} the view",
        prices.average(summary.avg_price)
    ))
}

/// The HUD Close button's hover: what leaves, and how.
#[must_use]
pub fn close_hover(summary: &PositionSummary) -> String {
    format!(
        "exit the {} {} at the next print (market)",
        position_word(summary.side),
        display_decimal(summary.quantity)
    )
}

/// The HUD Reverse button's hover: the position it closes and the one it opens.
#[must_use]
pub fn reverse_hover(summary: &PositionSummary) -> String {
    let qty = display_decimal(summary.quantity);
    format!(
        "close the {} {qty} and open {} {qty} at the next print",
        position_word(summary.side),
        position_word(summary.side.opposite())
    )
}

#[cfg(test)]
#[path = "format_tests.rs"]
mod format_tests;
