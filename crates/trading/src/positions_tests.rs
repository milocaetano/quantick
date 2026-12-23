use super::*;
use quantick_engine::civil::{CivilDate, TzOffset};

/// A free close of a position opened at `opened_ms`.
fn exit(
    side: Side,
    quantity: i64,
    entry: i64,
    price: i64,
    opened_ms: i64,
    closed_ms: i64,
) -> ClosedTrade {
    ClosedTrade::new(
        side,
        Decimal::from(quantity),
        Decimal::from(entry),
        Decimal::from(price),
        opened_ms,
        closed_ms,
    )
}

fn group(trades: &[ClosedTrade]) -> Positions {
    Positions::group(trades.iter().map(|trade| ((), trade)))
}

#[test]
fn a_short_left_in_two_exits_is_one_trade() {
    let trades = [
        exit(Side::Sell, 2, 170_000, 169_850, 10, 20),
        exit(Side::Sell, 1, 170_000, 169_700, 10, 30),
    ];
    let positions = group(&trades);
    assert_eq!(positions.len(), 1);
    let total = &positions.all()[0].total;
    assert_eq!(total.quantity, Decimal::from(3));
    assert_eq!(total.net_points(), Decimal::from(600));
    assert_eq!(total.net_points() / total.quantity, Decimal::from(200));
    assert_eq!(total.entry_price, Decimal::from(170_000));
    assert_eq!(total.exit_price, Decimal::from(169_800));
    assert_eq!((total.opened_ms, total.closed_ms), (10, 30));
    assert_eq!(positions.all()[0].exits, [0, 1]);
}

/// A label, each close with its journal session, and the positions expected.
type Case = (&'static str, Vec<(&'static str, ClosedTrade)>, usize);

#[test]
fn what_is_and_is_not_one_position() {
    let long = |opened, closed| exit(Side::Buy, 1, 100, 110, opened, closed);
    let short = |opened, closed| exit(Side::Sell, 1, 100, 90, opened, closed);
    let cases: [Case; 5] = [
        ("scale-in then one exit", vec![("a", long(1, 5))], 1),
        ("reversal", vec![("a", long(1, 5)), ("a", short(5, 9))], 2),
        (
            "close then re-enter",
            vec![("a", long(1, 5)), ("a", long(6, 9))],
            2,
        ),
        (
            "same open, other journal",
            vec![("a", long(1, 5)), ("b", long(1, 5))],
            2,
        ),
        (
            "same open, other side",
            vec![("a", long(1, 5)), ("a", short(1, 5))],
            2,
        ),
    ];
    for (name, rows, expected) in cases {
        let positions = Positions::group(rows.iter().map(|(journal, trade)| (*journal, trade)));
        assert_eq!(positions.len(), expected, "{name}");
    }
}

#[test]
fn positions_stand_in_the_order_of_their_last_exit() {
    let trades = [
        exit(Side::Buy, 1, 100, 110, 1, 5),
        exit(Side::Sell, 1, 100, 90, 6, 7),
        exit(Side::Buy, 1, 100, 120, 1, 9),
    ];
    let positions = group(&trades);
    assert_eq!(positions.all()[0].exits, [1]);
    assert_eq!(positions.all()[1].exits, [0, 2]);
    assert_eq!(positions.ordinal(0), 1);
    assert_eq!(positions.holding(2).total.closed_ms, 9);
}

/// Six positions over three days at -03:00, in points after fees: +30 (two exits
/// of one position, +10 and +20), -40, a scratch the fees made (+5 less 5),
/// +12, then -8 and -2 just after local midnight.
fn three_days() -> Vec<ClosedTrade> {
    const MIDNIGHT: i64 = 3 * 3_600_000 + 86_400_000;
    let long =
        |price: i64, opened: i64, closed: i64| exit(Side::Buy, 1, 100, price, opened, closed);
    let mut scratch = long(105, 30, 40);
    scratch.fees_points = Decimal::from(5);
    vec![
        long(110, 1, 2),
        long(120, 1, 3),
        long(60, 10, 20),
        scratch,
        long(112, 50, MIDNIGHT - 1),
        long(92, 60, MIDNIGHT),
        long(98, 70, MIDNIGHT + 1),
    ]
}

#[test]
fn the_tally_reads_positions_after_their_fees() {
    let tally = group(&three_days()).tally();
    assert_eq!((tally.count, tally.wins, tally.losses), (6, 2, 3));
    assert_eq!(tally.scratches(), 1);
    assert_eq!(tally.net, Decimal::from(-8));
    assert_eq!(
        (tally.gross_profit, tally.gross_loss),
        (Decimal::from(42), Decimal::from(50))
    );
    assert_eq!(
        (tally.largest_win, tally.largest_loss),
        (Decimal::from(30), Decimal::from(40))
    );
    assert_eq!(
        tally.win_rate_pct().map(|rate| rate.round_dp(4)),
        Some(Decimal::new(333_333, 4))
    );
    let none = group(&[]);
    assert_eq!(none.tally(), Tally::default());
    assert_eq!(none.tally().win_rate_pct(), None);
}

#[test]
fn a_whole_win_rate_takes_a_midpoint_to_the_even_number() {
    let cases = [
        (2, 3, Some(67)),
        (1, 8, Some(12)),
        (3, 8, Some(38)),
        (0, 4, Some(0)),
        (0, 0, None),
    ];
    for (wins, trades, expected) in cases {
        let rate = Positions::whole_win_rate(wins, trades);
        assert_eq!(rate, expected, "{wins} of {trades}");
    }
}

#[test]
fn a_day_holds_the_positions_whose_last_exit_it_holds() {
    let tz = TzOffset::new(-180);
    let positions = group(&three_days());
    let first = CivilDate::from_ms(1, tz);
    let last = CivilDate::from_ms(100_000_000, tz);
    let days = positions.by_day(tz);
    assert_eq!(days.len(), 3);
    // The epoch is 21:00 local: the first three closed the evening before
    // the fourth.
    assert_eq!(positions.closed_on(first, tz).count, 3);
    assert_eq!(days[&first.day_number()], positions.closed_on(first, tz));
    assert_eq!(positions.closed_on(last, tz).count, 2);
    assert_eq!(positions.closed_on(last, tz).net, Decimal::from(-10));
    assert_eq!(positions.closed_on(last.offset_days(1), tz).count, 0);
}

#[test]
fn runs_and_the_drawdown_follow_closing_order() {
    let positions = group(&three_days());
    assert_eq!(positions.longest_runs(), (1, 2));
    assert_eq!(positions.losses_in_a_row(), 2);
    assert_eq!(group(&three_days()[..4]).losses_in_a_row(), 0, "a scratch");
    let curve: Vec<i64> = vec![0, 10, 30, -10, -10, 2, -6, -8];
    let curve: Vec<Decimal> = curve.into_iter().map(Decimal::from).collect();
    assert_eq!(positions.equity_curve(), curve);
    assert_eq!(positions.drawdown(), Some((2, 3, Decimal::from(40))));
    assert_eq!(group(&[]).drawdown(), None);
}
