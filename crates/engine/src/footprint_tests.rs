use super::*;
use core::str::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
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

fn ladder(trades: &[Trade], group: &str) -> BarFootprint {
    let mut builder = FootprintBuilder::new(dec(group), DEFAULT_LEVEL_CAP);
    for t in trades {
        builder.push(t);
    }
    builder.close().expect("fixture pushed at least one trade")
}

#[test]
fn buckets_are_zero_anchored_floors_of_price_over_group() {
    // Group 0.5: 100.0 -> 200, 100.4 -> 200, 100.5 -> 201, 99.9 -> 199.
    let fp = ladder(
        &[
            trade(0, "100.0", "1", Side::Buy),
            trade(1, "100.4", "2", Side::Sell),
            trade(2, "100.5", "3", Side::Buy),
            trade(3, "99.9", "4", Side::Sell),
        ],
        "0.5",
    );
    let buckets: Vec<i64> = fp.levels().keys().copied().collect();
    assert_eq!(buckets, vec![199, 200, 201]);
    assert_eq!(fp.levels()[&200].buy, dec("1"));
    assert_eq!(fp.levels()[&200].sell, dec("2"));
    assert_eq!(fp.levels()[&200].trade_count, 2);
    assert_eq!(fp.levels()[&201].buy, dec("3"));
    assert_eq!(fp.levels()[&199].sell, dec("4"));
    assert_eq!(fp.bucket_price(200), dec("100.0"));
    assert!(!fp.is_aggregated());
}

#[test]
fn same_trades_produce_equal_footprints() {
    let trades = [
        trade(0, "36000.1", "1.5", Side::Buy),
        trade(1, "36000.2", "0.5", Side::Sell),
        trade(2, "35999.9", "2.25", Side::Buy),
    ];
    assert_eq!(ladder(&trades, "0.1"), ladder(&trades, "0.1"));
}

#[test]
fn close_resets_and_partial_tracks_the_open_bar() {
    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    assert!(builder.partial().is_none());
    assert!(builder.close().is_none());

    builder.push(&trade(0, "10", "1", Side::Buy));
    assert_eq!(builder.partial().unwrap().levels().len(), 1);
    let closed = builder.close().unwrap();
    assert_eq!(closed.levels()[&10].buy, dec("1"));

    assert!(builder.partial().is_none());
    builder.push(&trade(1, "11", "2", Side::Sell));
    let next = builder.close().unwrap();
    assert!(!next.levels().contains_key(&10), "close must start fresh");
    assert_eq!(next.levels()[&11].sell, dec("2"));
}

#[test]
fn exceeding_the_level_cap_doubles_the_group_and_says_so() {
    // Cap 4, group 1: six one-unit levels force two levels per bucket.
    let mut builder = FootprintBuilder::new(dec("1"), 4);
    for i in 0..6u64 {
        builder.push(&trade(i, &format!("{}", 100 + i), "1", Side::Buy));
    }
    let fp = builder.close().unwrap();
    assert!(fp.is_aggregated());
    assert_eq!(fp.group(), dec("2"));
    // Nothing was lost in the merge: total volume and trade count hold.
    let total: Decimal = fp.levels().values().map(|l| l.buy).sum();
    assert_eq!(total, dec("6"));
    let trades_total: u64 = fp.levels().values().map(|l| l.trade_count).sum();
    assert_eq!(trades_total, 6);
    // 100..=105 under group 2 is buckets 50, 51, 52 — pairs merged exactly.
    let buckets: Vec<i64> = fp.levels().keys().copied().collect();
    assert_eq!(buckets, vec![50, 51, 52]);
    assert_eq!(fp.levels()[&50].buy, dec("2"));
}

#[test]
fn poc_takes_the_highest_volume_and_ties_break_low() {
    let fp = ladder(
        &[
            trade(0, "10", "3", Side::Buy),
            trade(1, "11", "2", Side::Sell),
            trade(2, "12", "3", Side::Sell),
        ],
        "1",
    );
    // 10 and 12 tie at volume 3; the lower bucket wins, deterministically.
    assert_eq!(fp.poc(), Some(10));
}

#[test]
fn diagonal_imbalance_requires_both_ratio_and_min_qty() {
    // Level 10: buy 30. Level 9: sell 5. Diagonal 30 vs 5: ratio 6 >= 3
    // and difference 25 >= 20 -> buy imbalance at 10.
    // Level 9 sell 5 vs level 10 buy 30: no sell imbalance anywhere.
    let trades = [
        trade(0, "10", "30", Side::Buy),
        trade(1, "9", "5", Side::Sell),
    ];
    let fp = ladder(&trades, "1");
    assert_eq!(
        fp.imbalances(dec("3"), dec("20")),
        vec![Imbalance {
            bucket: 10,
            side: Side::Buy
        }]
    );
    // Raise min_qty past the difference and the same ladder goes quiet.
    assert!(fp.imbalances(dec("3"), dec("26")).is_empty());
}

#[test]
fn empty_diagonal_neighbour_is_gated_by_min_qty_alone() {
    // A lone 25-lot buy print with nothing below: ratio test is vacuous
    // against zero, min_qty 20 lets it through, min_qty 30 does not.
    let trades = [trade(0, "10", "25", Side::Buy)];
    let fp = ladder(&trades, "1");
    assert_eq!(
        fp.imbalances(dec("3"), dec("20")),
        vec![Imbalance {
            bucket: 10,
            side: Side::Buy
        }]
    );
    assert!(fp.imbalances(dec("3"), dec("30")).is_empty());
}

#[test]
fn stacked_zones_need_consecutive_same_side_runs() {
    // Buy imbalances at 10, 11, 12 (each buy dwarfs the sell below);
    // an isolated one at 15 must not form a zone of its own.
    let trades = [
        trade(0, "9", "1", Side::Sell),
        trade(1, "10", "30", Side::Buy),
        trade(2, "11", "30", Side::Buy),
        trade(3, "12", "30", Side::Buy),
        trade(4, "15", "30", Side::Buy),
    ];
    let fp = ladder(&trades, "1");
    assert_eq!(
        fp.stacked_zones(dec("3"), dec("20"), 3),
        vec![StackedZone {
            low_bucket: 10,
            high_bucket: 12,
            side: Side::Buy
        }]
    );
    // A run of two is not a stack of three.
    assert!(
        ladder(
            &[
                trade(0, "10", "30", Side::Buy),
                trade(1, "11", "30", Side::Buy),
            ],
            "1"
        )
        .stacked_zones(dec("3"), dec("20"), 3)
        .is_empty()
    );
}

#[test]
fn extreme_ratio_reads_the_ladder_ends_and_refuses_one_sided_levels() {
    // Low level: sell 49.1 vs buy 5 -> 9.82, the reference badge value.
    let fp = ladder(
        &[
            trade(0, "100", "49.1", Side::Sell),
            trade(1, "100", "5", Side::Buy),
            trade(2, "101", "1", Side::Buy),
        ],
        "1",
    );
    assert_eq!(fp.extreme_ratio(Extreme::Low), Some(dec("9.82")));
    // High level is buy-only: no finite ratio, and no invented stand-in.
    assert_eq!(fp.extreme_ratio(Extreme::High), None);
}

/// A corrupt print near `Decimal::MAX` over a sub-unit group must land in a saturated bucket,
/// and an overflowing extreme ratio must read as "no finite ratio", never a panic.
#[test]
fn absurd_feed_values_saturate_instead_of_panicking() {
    let mut builder = FootprintBuilder::new(dec("0.01"), DEFAULT_LEVEL_CAP);
    builder.push(&Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: Decimal::MAX,
        quantity: dec("1"),
        side: Side::Buy,
    });
    builder.push(&Trade {
        agg_id: 1,
        timestamp_ms: 1,
        price: Decimal::MIN,
        quantity: dec("1"),
        side: Side::Sell,
    });
    let fp = builder.close().unwrap();
    let buckets: Vec<i64> = fp.levels().keys().copied().collect();
    assert_eq!(buckets, vec![i64::MIN, i64::MAX]);

    // Ratio overflow: MAX over a tiny opposite side has no Decimal home.
    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    builder.push(&Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: dec("100"),
        quantity: Decimal::MAX,
        side: Side::Sell,
    });
    builder.push(&Trade {
        agg_id: 1,
        timestamp_ms: 1,
        price: dec("100"),
        quantity: dec("0.0000000000000000000000000001"),
        side: Side::Buy,
    });
    assert_eq!(builder.close().unwrap().extreme_ratio(Extreme::Low), None);
}

fn venue_bar(low: &str, high: &str, close: &str, buy: &str, sell: &str, trades: u64) -> crate::Bar {
    crate::Bar {
        open_time: 1_700_000_000_000,
        close_time: 1_700_000_060_000,
        open: dec(low),
        high: dec(high),
        low: dec(low),
        close: dec(close),
        buy_volume: dec(buy),
        sell_volume: dec(sell),
        trade_count: trades,
    }
}

/// The approximated ladder conserves every total exactly: shares round down and remainders land
/// in the close's row.
#[test]
fn an_approximated_ladder_conserves_volume_sides_and_count_exactly() {
    // 1.0 buy over three $1 rows: 0.333… truncated, remainder to close.
    let bar = venue_bar("100", "102.9", "100.5", "1", "0.2", 7);
    let ladder = BarFootprint::approximated(&bar, dec("1"), DEFAULT_LEVEL_CAP).unwrap();

    let buckets: Vec<i64> = ladder.levels().keys().copied().collect();
    assert_eq!(buckets, vec![100, 101, 102]);
    let total_buy: Decimal = ladder.levels().values().map(|l| l.buy).sum();
    let total_sell: Decimal = ladder.levels().values().map(|l| l.sell).sum();
    let total_count: u64 = ladder.levels().values().map(|l| l.trade_count).sum();
    assert_eq!(total_buy, dec("1"), "buy conserved exactly");
    assert_eq!(total_sell, dec("0.2"), "sell conserved exactly");
    assert_eq!(total_count, 7, "trade count conserved exactly");
    // The close's row (bucket 100) carries the remainders, so it is the
    // heaviest — every other row holds the truncated share.
    assert!(ladder.levels()[&100].buy > ladder.levels()[&101].buy);
    assert_eq!(ladder.levels()[&101], ladder.levels()[&102]);
    assert!(!ladder.is_aggregated());
}

#[test]
fn a_one_row_candle_puts_everything_in_that_row() {
    let bar = venue_bar("100.2", "100.7", "100.4", "3", "2", 5);
    let ladder = BarFootprint::approximated(&bar, dec("1"), DEFAULT_LEVEL_CAP).unwrap();
    assert_eq!(ladder.levels().len(), 1);
    assert_eq!(ladder.levels()[&100].buy, dec("3"));
    assert_eq!(ladder.levels()[&100].sell, dec("2"));
    assert_eq!(ladder.levels()[&100].trade_count, 5);
}

#[test]
fn a_bar_that_traded_nothing_yields_no_ladder() {
    assert!(
        BarFootprint::approximated(
            &venue_bar("100", "101", "100", "0", "0", 0),
            dec("1"),
            DEFAULT_LEVEL_CAP
        )
        .is_none()
    );
}

/// A span wider than the cap coarsens the grouping up front and says so
/// — same contract as the trade fold's cap, same honesty flag.
#[test]
fn an_oversized_span_coarsens_and_says_so() {
    let bar = venue_bar("100", "163", "120", "8", "0", 8);
    let ladder = BarFootprint::approximated(&bar, dec("1"), 32).unwrap();
    assert!(ladder.is_aggregated());
    assert_eq!(ladder.group(), dec("2"));
    let total: Decimal = ladder.levels().values().map(|l| l.buy).sum();
    assert_eq!(total, dec("8"));
    // An approximated ladder folds into a profile beside real ones.
    let profile = crate::VolumeProfile::merge([&ladder], DEFAULT_LEVEL_CAP).unwrap();
    assert_eq!(profile.total_volume(), dec("8"));
}

/// The doubled ladder equals the ladder a builder with the doubled base
/// group would have produced — the merge is exact, not approximate.
#[test]
fn coarsening_matches_a_natively_coarser_builder() {
    let trades: Vec<Trade> = (0..8u64)
        .map(|i| {
            trade(
                i,
                &format!("{}.5", 200 + i),
                "1.25",
                if i % 2 == 0 { Side::Buy } else { Side::Sell },
            )
        })
        .collect();

    let mut capped = FootprintBuilder::new(dec("1"), 4);
    for t in &trades {
        capped.push(t);
    }
    let coarse = capped.close().unwrap();
    let native = ladder(&trades, "2");

    assert!(coarse.is_aggregated());
    assert_eq!(coarse.group(), native.group());
    assert_eq!(coarse.levels(), native.levels());
}
