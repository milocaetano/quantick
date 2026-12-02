//! A bar's direction and the candle colour it wears, moved here with
//! `is_bullish` from the app.

use super::*;

fn dec(text: &str) -> rust_decimal::Decimal {
    <rust_decimal::Decimal as std::str::FromStr>::from_str(text).unwrap()
}

fn bar(open: &str, close: &str) -> quantick_engine::Bar {
    let open = dec(open);
    let close = dec(close);
    quantick_engine::Bar {
        open_time: 0,
        close_time: 0,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        buy_volume: rust_decimal::Decimal::ZERO,
        sell_volume: rust_decimal::Decimal::ZERO,
        trade_count: 1,
    }
}

#[test]
fn direction_reads_a_flat_bar_as_bullish() {
    assert!(is_bullish(&bar("100", "101")));
    assert!(is_bullish(&bar("100", "100")));
    assert!(!is_bullish(&bar("100", "99")));
}

/// The last-price chip picks its colour straight from the candle palette
/// using this predicate. Both are on the same canvas at the same price, so
/// a reader would take any disagreement as information — this pins them
/// to one another.
#[test]
fn the_candle_outline_follows_the_same_direction_the_chip_would_use() {
    let style = CandleStyle::default();
    for (open, close) in [("100", "101"), ("100", "100"), ("100", "99")] {
        let bar = bar(open, close);
        let chip = if is_bullish(&bar) {
            style.bull_outline
        } else {
            style.bear_outline
        };
        let candle = style.resolved(is_bullish(&bar), false);
        assert_eq!(
            [candle.outline[0], candle.outline[1], candle.outline[2]],
            chip,
            "{open}->{close} painted a candle and a chip of different colours"
        );
    }
}
