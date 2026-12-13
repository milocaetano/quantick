use super::*;
use crate::FillCosts;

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

fn fill(side: Side, quantity: i64, price: i64, agg_id: u64) -> Fill {
    Fill {
        timestamp_ms: i64::try_from(agg_id).unwrap_or(0) * 1000,
        agg_id,
        side,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        role: crate::FillRole::Close,
    }
}

/// Each netting decision, from a long 2 at 100 opened on print 1: what the
/// position becomes and what round trip, if any, the fill books.
#[test]
fn a_fill_nets_against_the_position_closing_before_opening() {
    let d = Decimal::from;
    // (name, fill, position after as (side, quantity, avg, opened print), round trip quantity)
    let rows = [
        (
            "add averages in",
            fill(Side::Buy, 2, 104, 2),
            Some((Side::Buy, d(4), d(102), 1)),
            None,
        ),
        (
            "reduce keeps the rest",
            fill(Side::Sell, 1, 104, 2),
            Some((Side::Buy, d(1), d(100), 1)),
            Some(1),
        ),
        (
            "exact close is flat",
            fill(Side::Sell, 2, 104, 2),
            None,
            Some(2),
        ),
        (
            "reversal opens the remainder",
            fill(Side::Sell, 3, 104, 2),
            Some((Side::Sell, d(1), d(104), 2)),
            Some(2),
        ),
    ];
    for (name, fill_, after, closed) in rows {
        let mut book = Book::new();
        assert_eq!(
            book.fill(&fill(Side::Buy, 2, 100, 1), ExitReason::Manual, None),
            None,
            "{name}: opens"
        );
        let trade = book.fill(&fill_, ExitReason::Reversal, None);
        let position = book
            .position()
            .map(|open| (open.side, open.quantity, open.avg_price, open.opened_agg_id));
        assert_eq!(position, after, "{name}: position");
        assert_eq!(
            trade.as_ref().map(|trade| trade.quantity),
            closed.map(Decimal::from),
            "{name}: round trip"
        );
        assert_eq!(
            book.closed_trades().len(),
            usize::from(closed.is_some()),
            "{name}: booked"
        );
        if let Some(trade) = trade {
            assert_eq!(trade.entry_price, d(100), "{name}: entry");
            assert_eq!(trade.exit_reason, ExitReason::Reversal, "{name}: reason");
            assert_eq!(trade.pnl_points, trade.quantity * d(4), "{name}: points");
        }
    }
}

/// A round trip carries its excursions, fees on both sides, the opener's
/// origin and the print ids; realized points are net of the fees.
#[test]
fn a_round_trip_books_excursions_fees_origin_and_prints() {
    let d = Decimal::from;
    let mut book = Book::new();
    book.set_costs(
        FillCosts::new(crate::Commission::PerContract(d(1)), 0, None, false).unwrap_or_default(),
    );
    let origin = TradeOrigin::Agent("bot".into());
    book.fill(
        &fill(Side::Sell, 2, 100, 1),
        ExitReason::Manual,
        Some(&origin),
    );
    book.observe(d(103));
    book.observe(d(97));
    let trade = book.fill(&fill(Side::Buy, 2, 98, 2), ExitReason::TakeProfit, None);
    let expected = ClosedTrade {
        exit_reason: ExitReason::TakeProfit,
        entry_agg_id: Some(1),
        exit_agg_id: Some(2),
        mae_points: Some(d(6)),
        mfe_points: Some(d(6)),
        fees_points: d(4),
        origin: Some(origin),
        ..ClosedTrade::new(Side::Sell, d(2), d(100), d(98), 1000, 2000)
    };
    assert_eq!(trade, Some(expected));
    assert_eq!(
        book.realized_points(),
        d(0),
        "4 points gross less 4 of fees"
    );

    let mut broker = Book::off_tape();
    broker.fill(&fill(Side::Buy, 1, 100, 1), ExitReason::Manual, None);
    let trade = broker.fill(&fill(Side::Sell, 1, 101, 2), ExitReason::Manual, None);
    assert_eq!(
        trade.map(|trade| (trade.entry_agg_id, trade.exit_agg_id)),
        Some((None, None)),
        "a broker's deal is proven by no print"
    );
}
