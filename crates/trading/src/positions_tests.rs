use super::*;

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
