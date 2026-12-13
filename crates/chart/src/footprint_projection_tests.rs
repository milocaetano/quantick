use super::*;
use quantick_engine::{DEFAULT_LEVEL_CAP, FootprintBuilder, Trade};
use std::str::FromStr as _;
fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}
#[test]
fn regrouping_by_integer_multiples_is_exact() {
    let mut builder = FootprintBuilder::new(dec("0.5"), DEFAULT_LEVEL_CAP);
    for (i, price) in ["100.0", "100.5", "101.0", "101.5"].iter().enumerate() {
        builder.push(&Trade {
            agg_id: i as u64,
            timestamp_ms: i as i64,
            price: dec(price),
            quantity: dec("1"),
            side: Side::Buy,
        });
    }
    let fp = builder.close().unwrap();
    let rows = regroup(&fp, 2);
    // Buckets 200..=203 halve into rows 100 and 101, two units each.
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[&100].buy, dec("2"));
    assert_eq!(rows[&101].buy, dec("2"));
    // k = 1 is the identity.
    assert_eq!(&regroup(&fp, 1), fp.levels());
}

#[test]
fn quantities_abbreviate_into_fixed_weight_cells() {
    assert_eq!(fmt_qty(dec("58100")), "58.1k");
    assert_eq!(fmt_qty(dec("1230000")), "1.2M");
    assert_eq!(fmt_qty(dec("736")), "736");
    assert_eq!(fmt_qty(dec("0.5234")), "0.52");
    assert_eq!(fmt_qty(dec("12.345")), "12.35");
    assert_eq!(fmt_qty(dec("-1500")), "-1.5k");
    // A value that rounds past its suffix rolls to the next one: never
    // "1000.0k" — seven glyphs where the cell budget assumes five.
    assert_eq!(fmt_qty(dec("999960")), "1.0M");
    assert_eq!(fmt_qty(dec("999.96")), "1.0k");
}

/// A delta that rounds to zero at display resolution has no sign and no
/// text at all: "-0.00" reads as broken software, and the minus on
/// nothing is a wrong-side whisper (panel must-fix).
#[test]
fn display_zero_deltas_are_never_signed() {
    assert_eq!(fmt_delta(dec("-0.0004")).as_deref(), Some("-0.0004"));
    assert_eq!(fmt_delta(dec("0")), None);
    assert_eq!(fmt_delta(dec("-0.43")).as_deref(), Some("-0.43"));
    assert_eq!(fmt_delta(dec("58100")).as_deref(), Some("58.1k"));
}

#[test]
fn adjacent_bars_at_one_price_coalesce_into_one_zone_mark() {
    let zone = |low: i64, high: i64| StackedZone {
        low_bucket: low,
        high_bucket: high,
        side: Side::Buy,
    };
    let (marks, dropped) = coalesce_zones(
        vec![
            (10, zone(100, 103)),
            (11, zone(101, 104)),
            (14, zone(100, 103)),
        ],
        24,
    );
    assert!(!dropped);
    assert_eq!(
        marks,
        vec![
            ZoneMark {
                first_slot: 10,
                last_slot: 11,
                low_bucket: 100,
                high_bucket: 104,
                side: Side::Buy,
            },
            // Slot 14 does not touch slot 11: a separate market fact.
            ZoneMark {
                first_slot: 14,
                last_slot: 14,
                low_bucket: 100,
                high_bucket: 103,
                side: Side::Buy,
            },
        ]
    );
}

#[test]
fn the_zone_cap_keeps_the_tallest_stacks_and_says_it_dropped_some() {
    let zones: Vec<(usize, StackedZone)> = (0..40)
        .map(|i| {
            (
                i * 2, // gaps, so nothing coalesces
                StackedZone {
                    low_bucket: 1000 + i as i64 * 10,
                    high_bucket: 1000 + i as i64 * 10 + (i as i64 % 7),
                    side: Side::Sell,
                },
            )
        })
        .collect();
    let (marks, dropped) = coalesce_zones(zones, 5);
    assert!(dropped);
    assert_eq!(marks.len(), 5);
    // Every survivor is at least as tall as the tallest loser would be.
    assert!(
        marks
            .iter()
            .all(|mark| mark.high_bucket - mark.low_bucket >= 5)
    );
}

#[test]
fn the_adaptive_floor_reads_the_screens_own_percentile() {
    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    for (i, qty) in ["1", "2", "3", "4", "100"].iter().enumerate() {
        builder.push(&Trade {
            agg_id: i as u64,
            timestamp_ms: i as i64,
            price: Decimal::from(100 + i as i64),
            quantity: dec(qty),
            side: Side::Buy,
        });
    }
    let fp = builder.close().unwrap();
    let floor = adaptive_min_qty(std::iter::once(&fp));
    // Five levels, p60 lands on the third-smallest volume: one big
    // print does not drag the floor up to itself.
    assert_eq!(floor, dec("3"));
    assert_eq!(adaptive_min_qty(std::iter::empty()), Decimal::ZERO);
}

/// The bar's delta is the sum of its rows', and a bar balanced at
/// display resolution prints no chip at all.
#[test]
fn a_bars_delta_is_the_sum_of_its_rows() {
    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    for (i, (price, qty, side)) in [
        ("100", "3", Side::Buy),
        ("101", "1", Side::Sell),
        ("102", "0.5", Side::Buy),
    ]
    .into_iter()
    .enumerate()
    {
        builder.push(&Trade {
            agg_id: i as u64,
            timestamp_ms: i as i64,
            price: dec(price),
            quantity: dec(qty),
            side,
        });
    }
    assert_eq!(bar_delta(&builder.close().unwrap()), dec("2.5"));

    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    for (i, side) in [Side::Buy, Side::Sell].into_iter().enumerate() {
        builder.push(&Trade {
            agg_id: i as u64,
            timestamp_ms: i as i64,
            price: dec("100"),
            quantity: dec("2"),
            side,
        });
    }
    let flat = builder.close().unwrap();
    assert_eq!(bar_delta(&flat), Decimal::ZERO);
    assert_eq!(fmt_delta(bar_delta(&flat)), None, "no winner, no chip");
}
