use quantick_engine::{Bar, BarBuilder, DealBarBuilder, DealCounterInput, DealSample, Side, Trade};
use quantick_sources::plugin::{PluginTradeSide, PluginTradeWire};
use rust_decimal::Decimal;

use super::DealTally;

/// One aggression: `(time, price, side, deals)`, each deal one contract.
type Aggression = (i64, i64, PluginTradeSide, u64);

const TAPE: [Aggression; 8] = [
    (100, 100, PluginTradeSide::Buy, 2),
    (200, 101, PluginTradeSide::Sell, 3),
    (1_100, 102, PluginTradeSide::Buy, 4),
    (1_200, 101, PluginTradeSide::Sell, 1),
    (2_100, 103, PluginTradeSide::Buy, 3),
    (2_200, 102, PluginTradeSide::Sell, 2),
    (3_100, 104, PluginTradeSide::Buy, 5),
    (4_100, 105, PluginTradeSide::Buy, 1),
];

fn print(&(time, price, side, deals): &Aggression, quantity: u64) -> PluginTradeWire {
    PluginTradeWire {
        timestamp_ms: time,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
        trade_id: None,
        deal_count: Some(deals.min(quantity)),
    }
}

/// The readings `prints` yield, then the deal bars they cut with prints counted per deal.
fn readings_and_bars(prints: &[PluginTradeWire]) -> (Vec<DealSample>, Vec<Bar>) {
    let mut tally = DealTally::default();
    let readings: Vec<DealSample> = prints
        .iter()
        .filter_map(|p| tally.count("WIN", p))
        .collect();
    let mut builder = DealBarBuilder::new(5);
    for reading in &readings {
        DealCounterInput::observe(&mut builder, *reading);
    }
    let mut bars = Vec::new();
    for (agg_id, p) in (1..).zip(prints) {
        let side = if p.side == PluginTradeSide::Sell {
            Side::Sell
        } else {
            Side::Buy
        };
        let trade = Trade {
            agg_id,
            timestamp_ms: p.timestamp_ms,
            price: p.price,
            quantity: p.quantity,
            side,
        };
        bars.extend(builder.push(&trade).map(|bar| Bar {
            trade_count: 0,
            ..bar
        }));
    }
    (readings, bars)
}

#[test]
fn deal_bars_over_merged_prints_equal_those_over_the_raw_fills() {
    let merged: Vec<_> = TAPE.iter().map(|a| print(a, a.3)).collect();
    let raw: Vec<_> = TAPE
        .iter()
        .flat_map(|a| (0..a.3).map(move |_| print(a, 1)))
        .collect();
    let (merged_readings, merged_bars) = readings_and_bars(&merged);
    let (raw_readings, raw_bars) = readings_and_bars(&raw);
    let totals: Vec<(i64, u64)> = merged_readings
        .iter()
        .map(|r| (r.time_ms, r.session_deals))
        .collect();
    assert_eq!(totals, [(200, 5), (1_200, 10), (2_200, 15), (3_100, 20)]);
    assert_eq!(raw_readings, merged_readings);
    assert_eq!(merged_bars.len(), 2, "deals 10..15 and 15..20 close bars");
    assert_eq!(raw_bars, merged_bars);
}

#[test]
fn prints_without_a_count_or_older_than_the_newest_move_no_reading() {
    let mut tally = DealTally::default();
    let mut count = |time: i64, deals: Option<u64>| {
        let p = PluginTradeWire {
            deal_count: deals,
            ..print(&(time, 100, PluginTradeSide::Buy, 1), 1)
        };
        tally.count("WIN", &p).map(|r| (r.time_ms, r.session_deals))
    };
    assert_eq!(
        count(1_500, Some(2)),
        None,
        "the first print opens the count"
    );
    assert_eq!(
        count(2_500, None),
        None,
        "a print with no count is not counted"
    );
    assert_eq!(
        count(900, Some(7)),
        None,
        "a re-sent older print is not counted"
    );
    assert_eq!(count(2_100, Some(1)), Some((1_500, 2)));
}
