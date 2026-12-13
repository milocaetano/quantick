use super::*;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn sample_bar() -> Bar {
    Bar {
        open_time: 1_700_000_000_000,
        close_time: 1_700_000_000_450,
        open: dec("36000.10"),
        high: dec("36000.20"),
        low: dec("36000.00"),
        close: dec("36000.00"),
        buy_volume: dec("0.015"),
        sell_volume: dec("0.250"),
        trade_count: 3,
    }
}

#[test]
fn parses_a_small_fixture() {
    let text = "\
# a couple of trades
agg_id,timestamp_ms,price,quantity,side
1,1700000000000,36000.10,0.005,buy

2,1700000000200,36000.20,0.010,sell
";
    let trades = parse_trades(text).unwrap();
    assert_eq!(trades.len(), 2);
    assert_eq!(
        trades[0],
        Trade {
            agg_id: 1,
            timestamp_ms: 1_700_000_000_000,
            price: dec("36000.10"),
            quantity: dec("0.005"),
            side: Side::Buy,
        }
    );
    assert_eq!(trades[1].side, Side::Sell);
}

#[test]
fn round_trips_through_write_and_parse() {
    let trades = vec![
        Trade {
            agg_id: 10,
            timestamp_ms: 1_700_000_000_000,
            price: dec("36000.10"),
            quantity: dec("0.005"),
            side: Side::Buy,
        },
        Trade {
            agg_id: 11,
            timestamp_ms: 1_700_000_000_050,
            price: dec("35999.90"),
            quantity: dec("2.5"),
            side: Side::Sell,
        },
    ];
    let text = write_trades(&trades);
    assert!(text.starts_with(HEADER));
    assert_eq!(parse_trades(&text).unwrap(), trades);
}

#[test]
fn write_is_deterministic() {
    let trades = vec![Trade {
        agg_id: 1,
        timestamp_ms: 1,
        price: dec("1.23"),
        quantity: dec("4.5"),
        side: Side::Buy,
    }];
    assert_eq!(write_trades(&trades), write_trades(&trades));
}

#[test]
fn rejects_wrong_field_count() {
    let err = parse_trades("1,2,3\n").unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("found 3"), "{}", err.message);
}

#[test]
fn rejects_unknown_side() {
    let err = parse_trades("1,2,3.0,4.0,hold\n").unwrap_err();
    assert!(err.message.contains("hold"), "{}", err.message);
}

#[test]
fn reports_the_offending_line_number() {
    let text = "1,1,1.0,1.0,buy\nnot,a,valid,trade,row,extra\n";
    let err = parse_trades(text).unwrap_err();
    assert_eq!(err.line, 2);
}

#[test]
fn bars_round_trip_through_write_and_parse() {
    let bars = vec![sample_bar()];
    let text = write_bars(&bars);
    assert!(text.starts_with(BAR_HEADER));
    assert_eq!(parse_bars(&text).unwrap(), bars);
}

#[test]
fn bar_write_is_deterministic() {
    let bars = vec![sample_bar()];
    assert_eq!(write_bars(&bars), write_bars(&bars));
}

#[test]
fn rejects_bar_with_wrong_field_count() {
    let err = parse_bars("1,2,3\n").unwrap_err();
    assert_eq!(err.line, 1);
    assert!(err.message.contains("found 3"), "{}", err.message);
}
