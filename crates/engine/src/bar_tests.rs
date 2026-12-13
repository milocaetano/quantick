use super::*;
use crate::BarBuilder as _;
use core::str::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

#[test]
fn volume_and_delta_are_derived() {
    let bar = Bar {
        open_time: 1_700_000_000_000,
        close_time: 1_700_000_000_500,
        open: dec("36000.0"),
        high: dec("36010.0"),
        low: dec("35990.0"),
        close: dec("36005.0"),
        buy_volume: dec("1.5"),
        sell_volume: dec("0.4"),
        trade_count: 7,
    };
    assert_eq!(bar.volume(), dec("1.9"));
    assert_eq!(bar.delta(), dec("1.1"));
}

fn trade(agg_id: u64, price: &str, quantity: &str, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1_700_000_000_000 + agg_id as i64 * 10,
        price: dec(price),
        quantity: dec(quantity),
        side,
    }
}

/// The public fold and the builders' accumulation are the same fold: no private variant.
#[test]
fn folding_trades_by_hand_reaches_the_builders_own_partial() {
    let trades = [
        trade(0, "36000.0", "1.0", Side::Buy),
        trade(1, "36010.5", "0.25", Side::Sell),
        trade(2, "35990.25", "2.5", Side::Buy),
        trade(3, "36005.0", "0.75", Side::Sell),
    ];

    // A threshold high enough that nothing closes: the builder's partial
    // is the whole run.
    let mut builder = crate::TickBarBuilder::new(100);
    for t in &trades {
        assert!(
            builder.push(t).is_none(),
            "the fixture must not close a bar"
        );
    }

    let mut folded: Option<Bar> = None;
    for t in &trades {
        match &mut folded {
            None => folded = Some(Bar::opened_by(t)),
            Some(bar) => bar.extend(t),
        }
    }

    assert_eq!(folded.as_ref(), builder.partial());
}

/// Absorbing a later bar equals the bar a builder cuts from both runs taken as one.
#[test]
fn absorbing_a_later_bar_summarises_both_runs_as_one() {
    let trades = [
        trade(0, "36000.0", "1.0", Side::Buy),
        trade(1, "36010.5", "0.25", Side::Sell),
        trade(2, "35990.25", "2.5", Side::Buy),
        trade(3, "36005.0", "0.75", Side::Sell),
    ];
    let fold = |run: &[Trade]| {
        let mut bar = Bar::opened_by(&run[0]);
        for t in &run[1..] {
            bar.extend(t);
        }
        bar
    };
    let mut earlier = fold(&trades[..2]);
    earlier.absorb(&fold(&trades[2..]));
    assert_eq!(earlier, fold(&trades));

    let mut saturated = fold(&trades[..1]);
    saturated.buy_volume = Decimal::MAX;
    saturated.trade_count = u64::MAX;
    saturated.absorb(&fold(&trades[2..]));
    assert_eq!(saturated.buy_volume, Decimal::MAX);
    assert_eq!(saturated.trade_count, u64::MAX);
}

/// A one-lot sell at `timestamp_ms`, so a test reads as a tape of stamps and prices.
fn print_at(timestamp_ms: i64, price: &str) -> Trade {
    Trade {
        timestamp_ms,
        ..trade(0, price, "1.0", Side::Sell)
    }
}

/// #1355: a print stamped before the close folds its extremes and volume but never moves the
/// close or its stamp back; a stamp tie goes to the later arrival.
#[test]
fn extending_with_an_earlier_stamped_print_never_moves_the_close_back() {
    let mut bar = Bar::opened_by(&print_at(2100, "101"));
    bar.extend(&print_at(2000, "99"));
    assert_eq!(
        (bar.open_time, bar.close_time, bar.open, bar.close, bar.low),
        (2100, 2100, dec("101"), dec("101"), dec("99")),
        "stamped before the open"
    );
    bar.extend(&print_at(2500, "104"));
    bar.extend(&print_at(2300, "106"));
    assert_eq!(
        (bar.close_time, bar.close, bar.high),
        (2500, dec("104"), dec("106")),
        "stamped between the open and the close"
    );
    bar.extend(&print_at(2500, "103"));
    assert_eq!((bar.close_time, bar.close), (2500, dec("103")), "a tie");
    assert_eq!((bar.trade_count, bar.sell_volume), (5, dec("5.0")));
}

/// Absorbing a bar that closed before this one keeps this close and its stamp.
#[test]
fn absorbing_an_earlier_closing_bar_never_moves_the_close_back() {
    let mut bar = Bar::opened_by(&print_at(2100, "101"));
    bar.extend(&print_at(2500, "104"));
    bar.absorb(&Bar::opened_by(&print_at(2200, "98")));
    assert_eq!(
        (
            bar.open_time,
            bar.close_time,
            bar.close,
            bar.low,
            bar.trade_count
        ),
        (2100, 2500, dec("104"), dec("98"), 3)
    );
}

/// Side totals saturate: quantities come from an untrusted feed.
#[test]
fn extending_saturates_instead_of_overflowing_a_side() {
    let mut bar = Bar::opened_by(&trade(0, "1.0", "1.0", Side::Buy));
    bar.buy_volume = Decimal::MAX;
    bar.extend(&trade(1, "1.0", "1.0", Side::Buy));
    assert_eq!(bar.buy_volume, Decimal::MAX);
    assert_eq!(bar.trade_count, 2);
}
