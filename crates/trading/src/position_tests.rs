use super::*;

/// `ClosedTrade::new` books the gross the prices imply, signed by side, and
/// leaves every field a real producer decides at its honest default.
#[test]
fn a_new_closed_trade_books_the_prices_gross_and_nothing_else() {
    let rows = [
        ("long win", Side::Buy, 2, 100, 103, 6),
        ("long loss", Side::Buy, 1, 100, 97, -3),
        ("short win", Side::Sell, 3, 100, 98, 6),
        ("short loss", Side::Sell, 1, 100, 104, -4),
    ];
    for (name, side, quantity, entry, exit, pnl) in rows {
        let trade = ClosedTrade::new(
            side,
            Decimal::from(quantity),
            Decimal::from(entry),
            Decimal::from(exit),
            10,
            20,
        );
        assert_eq!(trade.pnl_points, Decimal::from(pnl), "{name}");
        assert_eq!(trade.net_points(), Decimal::from(pnl), "{name}: free");
        assert_eq!((trade.opened_ms, trade.closed_ms), (10, 20), "{name}");
        assert_eq!(trade.exit_reason, ExitReason::Manual, "{name}");
        assert_eq!(
            (trade.entry_agg_id, trade.exit_agg_id),
            (None, None),
            "{name}"
        );
        assert_eq!((trade.mae_points, trade.mfe_points), (None, None), "{name}");
        assert_eq!(trade.fees_points, Decimal::ZERO, "{name}");
    }
}
