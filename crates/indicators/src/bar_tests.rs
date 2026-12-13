use super::*;
use std::str::FromStr as _;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn sample() -> Bar {
    Bar {
        open_time: 1_700_000_000_000,
        close_time: 1_700_000_000_450,
        open: dec("36000.10"),
        high: dec("36000.20"),
        low: dec("36000.00"),
        close: dec("36000.15"),
        buy_volume: dec("1.5"),
        sell_volume: dec("0.4"),
        trade_count: 7,
    }
}

#[test]
fn converts_every_field() {
    let ib = IndicatorBar::from(&sample());
    assert_eq!(ib.open_time, 1_700_000_000_000);
    assert_eq!(ib.close_time, 1_700_000_000_450);
    assert_eq!(ib.open, 36000.10);
    assert_eq!(ib.high, 36000.20);
    assert_eq!(ib.low, 36000.00);
    assert_eq!(ib.close, 36000.15);
    assert_eq!(ib.buy_volume, 1.5);
    assert_eq!(ib.sell_volume, 0.4);
    assert_eq!(ib.trade_count, 7.0);
    assert_eq!(ib.poc, None);
}

#[test]
fn derived_series_match_their_definitions() {
    let ib = IndicatorBar::from(&sample());
    assert_eq!(ib.volume(), 1.9);
    assert!((ib.delta() - 1.1).abs() < 1e-12);
    assert_eq!(ib.hl2(), (36000.20 + 36000.00) / 2.0);
    assert_eq!(ib.hlc3(), (36000.20 + 36000.00 + 36000.15) / 3.0);
    assert_eq!(
        ib.ohlc4(),
        (36000.10 + 36000.20 + 36000.00 + 36000.15) / 4.0
    );
    assert_eq!(
        ib.hlcc4(),
        (36000.20 + 36000.00 + 36000.15 + 36000.15) / 4.0
    );
}

#[test]
fn conversion_is_deterministic() {
    let bar = sample();
    assert_eq!(IndicatorBar::from(&bar), IndicatorBar::from(&bar));
}
