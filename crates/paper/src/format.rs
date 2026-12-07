//! How a simulated number, a side and a journal folder are spelled.
//!
//! The words every paper surface shares, so the chart and the journal can never
//! spell the same number two ways.
//!
//! Presentation only: nothing here holds state or reads a clock.

use quantick_engine::Side;
use quantick_engine::display::display_decimal;
use quantick_trading::{EntryKind, OrderRole};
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
    let quantity = quantity.map_or_else(|| "?".to_owned(), fmt_decimal);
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
) -> String {
    let name = order_line_name(order);
    if !expanded {
        return format!("{name} {}", fmt_decimal(order.quantity));
    }
    format!(
        "#{plate} {name} {} @ {}{}",
        fmt_decimal(order.quantity),
        fmt_decimal(shown),
        cancels(order),
    )
}

/// A working order's row in the dock: kind, size and price (`LMT 1 @ 95`).
#[must_use]
pub fn order_row_text(order: &quantick_trading::Order) -> String {
    format!(
        "{} {} @ {}{}",
        kind_short(order.kind),
        fmt_decimal(order.quantity),
        order.price.map_or_else(String::new, fmt_decimal),
        cancels(order),
    )
}

/// The self-cancel level an order carries (` · cancels @ 105`), empty without
/// one: an order that can vanish on its own never does so unannounced.
fn cancels(order: &quantick_trading::Order) -> String {
    order.cancel_at.map_or_else(String::new, |cancel| {
        format!(" · cancels @ {}", fmt_decimal(cancel))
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
) -> String {
    let points = quantick_trading::signed_points(side, reference, shown, share);
    format!(
        "{} {} · {} · {}",
        leg.word(),
        fmt_decimal(shown),
        fmt_decimal(share),
        pnl.reader.compact(pnl.symbol, points, share),
    )
}

/// A value for display: at most two places, trailing zeros stripped —
/// prices and quantities on every paper surface, so an average price of
/// `1.3333333333` reads `1.33`.
pub fn fmt_decimal(value: Decimal) -> String {
    display_decimal(value)
}

/// Exact value, trailing zeros stripped — for the journal and its exports,
/// which are the source of truth and never round.
pub fn fmt_exact(value: Decimal) -> String {
    value.normalize().to_string()
}

/// Points rounded for display (the stored value stays exact).
pub fn fmt_points(value: Decimal) -> String {
    fmt_decimal(value)
}

/// Signed points: an explicit `+` on gains so a green `12` can never be
/// misread as a count.
pub fn fmt_signed_points(value: Decimal) -> String {
    if value > Decimal::ZERO {
        format!("+{}", fmt_points(value))
    } else {
        fmt_points(value)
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

/// Whether `text` writes any [`signed_figure`].
pub fn has_signed_figure(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| signed_figure(word).is_some())
}

/// `38s`, `4m 18s`, `1h 02m` — a trade's age in venue time.
pub fn fmt_duration_ms(ms: i64) -> String {
    let seconds = (ms / 1000).max(0);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60)
    }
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
pub fn caret_text(summary: &PositionSummary, drift: EntryDrift) -> Option<String> {
    let word = match drift {
        EntryDrift::OnScreen => return None,
        EntryDrift::Above => "above",
        EntryDrift::Below => "below",
    };
    Some(format!(
        "entry {} {word} the view",
        fmt_decimal(summary.avg_price)
    ))
}

/// The HUD Close button's hover: what leaves, and how.
#[must_use]
pub fn close_hover(summary: &PositionSummary) -> String {
    format!(
        "exit the {} {} at the next print (market)",
        position_word(summary.side),
        fmt_decimal(summary.quantity)
    )
}

/// The HUD Reverse button's hover: the position it closes and the one it opens.
#[must_use]
pub fn reverse_hover(summary: &PositionSummary) -> String {
    let qty = fmt_decimal(summary.quantity);
    format!(
        "close the {} {qty} and open {} {qty} at the next print",
        position_word(summary.side),
        position_word(summary.side.opposite())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_format_by_magnitude() {
        assert_eq!(fmt_duration_ms(38_000), "38s");
        assert_eq!(fmt_duration_ms(258_000), "4m 18s");
        assert_eq!(fmt_duration_ms(3_720_000), "1h 02m");
        assert_eq!(fmt_duration_ms(-5), "0s", "clock skew never explodes");
    }

    #[test]
    fn only_a_signed_number_is_a_signed_figure() {
        assert_eq!(signed_figure("+24.77 "), Some(Decimal::new(2477, 2)));
        assert_eq!(signed_figure("-3"), Some(Decimal::from(-3)));
        for word in ["24.77", "+", "-pts", "x", ""] {
            assert_eq!(signed_figure(word), None, "{word:?}");
        }
        assert!(has_signed_figure("TP 2 +45.00 BRL"));
        assert!(!has_signed_figure("BUY LMT 2 @ 75916.41"));
    }

    #[test]
    fn signed_points_always_carry_their_sign() {
        assert_eq!(fmt_signed_points(Decimal::from(12)), "+12");
        assert_eq!(fmt_signed_points(Decimal::from(-3)), "-3");
        assert_eq!(fmt_signed_points(Decimal::ZERO), "0");
    }

    #[test]
    fn compact_points_fit_a_day_cell() {
        for (value, spelled) in [
            (Decimal::new(125_050, 2), "+1250"),
            (Decimal::new(-125_099, 2), "-1250"),
            (Decimal::from(9_999), "+9999"),
            (Decimal::from(10_000), "+10k"),
            (Decimal::from(-12_480), "-12k"),
            (Decimal::from(999_999), "+999k"),
            (Decimal::from(-1_250_000), "-1M"),
            (Decimal::new(75, 2), "0"),
            (Decimal::new(-75, 2), "0"),
            (Decimal::ZERO, "0"),
        ] {
            let text = fmt_compact_signed_points(value);
            assert_eq!(text, spelled, "{value}");
            assert!(text.len() <= 5, "{text}");
        }
    }

    #[test]
    fn display_values_carry_at_most_two_decimals() {
        let third = Decimal::from(4) / Decimal::from(3);
        assert_eq!(fmt_decimal(third), "1.33");
        assert_eq!(fmt_decimal(Decimal::new(-5, 3)), "-0.005");
        assert_eq!(fmt_decimal(Decimal::new(510, 2)), "5.1");
        assert_eq!(fmt_decimal(Decimal::from(12)), "12");
        assert_eq!(fmt_decimal(Decimal::ZERO), "0");
        assert_eq!(fmt_signed_points(third), "+1.33");
    }

    #[test]
    fn an_exit_reason_reads_as_words() {
        use quantick_trading::ExitReason;
        for (reason, word) in [
            (ExitReason::StopLoss, "stop loss"),
            (ExitReason::TakeProfit, "take profit"),
            (ExitReason::Manual, "manual"),
            (ExitReason::Reversal, "reversal"),
            (ExitReason::Reset, "reset"),
        ] {
            assert_eq!(exit_reason_word(reason), word, "{reason:?}");
        }
    }

    #[test]
    fn drift_reads_the_entry_row_against_the_pane_edges() {
        assert_eq!(entry_drift(50.0, 0.0, 400.0), EntryDrift::OnScreen);
        assert_eq!(entry_drift(-1.0, 0.0, 400.0), EntryDrift::Above);
        assert_eq!(entry_drift(401.0, 0.0, 400.0), EntryDrift::Below);
    }

    #[test]
    fn the_caret_names_the_price_and_the_direction() {
        let summary = PositionSummary {
            side: Side::Buy,
            quantity: Decimal::ONE,
            avg_price: Decimal::new(1055, 1),
            open_points: None,
            stop_loss: None,
            take_profit: None,
            laddered: false,
        };
        assert_eq!(caret_text(&summary, EntryDrift::OnScreen), None);
        let above = caret_text(&summary, EntryDrift::Above).expect("off-screen carets");
        assert!(
            above.contains("105.5") && above.contains("above"),
            "{above}"
        );
        let below = caret_text(&summary, EntryDrift::Below).expect("off-screen carets");
        assert!(below.contains("below"), "{below}");
    }

    #[test]
    fn exact_values_never_round() {
        assert_eq!(fmt_exact(Decimal::new(13_333, 4)), "1.3333");
        assert_eq!(fmt_exact(Decimal::new(510, 2)), "5.1");
    }
}
