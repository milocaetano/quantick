use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use super::*;

const MINUTE: i64 = 60_000;

fn print(at_ms: i64, price: i64) -> Trade {
    Trade {
        agg_id: at_ms.unsigned_abs(),
        timestamp_ms: at_ms,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn read(interval_ms: i64, bars: usize) -> BarsRead {
    BarsRead {
        timeframe: "any".to_owned(),
        interval_ms,
        bars,
    }
}

fn prints(trades: &[Trade], gaps: &[(i64, i64)], whole_from_ms: Option<i64>) -> Prints {
    let mut ranges = PrintRanges::default();
    ranges.note_gaps(gaps, whole_from_ms);
    Prints::of(&trades.iter().cloned().collect(), &ranges)
}

/// One print a minute at the minute's own number, from minute 1 to `last`.
fn minutes(last: i64) -> Vec<Trade> {
    (1..=last)
        .map(|at| print(at * MINUTE + 10_000, at))
        .collect()
}

/// A walk over a few hours with quiet stretches, late prints and bursts, the
/// same on every run.
fn walk() -> Vec<Trade> {
    let mut seed = 7_u64;
    let mut at = 1_000;
    (0..4_000)
        .map(|_| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let roll = i64::try_from(seed >> 40).expect("24 bits");
            at += match roll % 50 {
                0 => 5 * MINUTE,
                1 => -2_000,
                _ => roll % 4_000,
            };
            print(at, 100 + roll % 37)
        })
        .collect()
}

#[test]
fn the_bars_are_the_newest_of_a_fold_of_every_print() {
    let trades = walk();
    for interval in [15_000, MINUTE, 5 * MINUTE, 60 * MINUTE] {
        let mut builder = TimeBarBuilder::new(interval);
        let mut all: Vec<Bar> = trades.iter().filter_map(|t| builder.push(t)).collect();
        all.extend(builder.partial().cloned());
        for wanted in [1, 2, 5, 500] {
            let bars = prints(&trades, &[], None).bars(&read(interval, wanted));
            let Ok(bars) = bars else {
                assert!(all.len() - 1 < wanted, "{interval} ms, {wanted} bars");
                continue;
            };
            assert!(bars.len() >= wanted, "{interval} ms, {wanted} bars");
            assert!(bars.len() < all.len(), "the first bar may be cut: dropped");
            let newest = &all[all.len() - bars.len()..];
            assert!(
                bars.iter().map(|bar| &bar.bar).eq(newest),
                "{interval} ms, {wanted} bars"
            );
            let forming: Vec<bool> = bars.iter().map(|bar| bar.forming).collect();
            assert_eq!(forming.iter().position(|&f| f), Some(bars.len() - 1));
        }
    }
}

#[test]
fn a_bar_says_when_data_was_lost_in_it() {
    let gapped = |gaps: &[(i64, i64)], whole_from_ms| -> Vec<i64> {
        let prints = prints(&minutes(6), gaps, whole_from_ms);
        let bars = prints.bars(&read(MINUTE, 5)).expect("bars");
        (bars.iter().filter(|bar| bar.gap))
            .map(|bar| bar.bar.open_time / MINUTE)
            .collect()
    };
    let at = |minute: i64, second: i64| minute * MINUTE + second * 1_000;
    let none: [i64; 0] = [];
    for (name, gaps, whole_from_ms, expected) in [
        ("no gap", vec![], None, &none[..]),
        ("inside one bar", vec![(at(4, 20), at(4, 40))], None, &[4]),
        (
            "across a close",
            vec![(at(3, 50), at(4, 10))],
            None,
            &[3, 4],
        ),
        (
            "lost at one instant",
            vec![(at(5, 5), at(5, 5))],
            None,
            &[5],
        ),
        ("before them all", vec![(at(0, 5), at(0, 50))], None, &none),
        ("older gaps forgotten", vec![], Some(at(4, 30)), &[2, 3, 4]),
    ] {
        assert_eq!(gapped(&gaps, whole_from_ms), expected, "{name}");
    }
}

#[test]
fn prints_that_hold_no_whole_bar_are_a_fact_not_known() {
    for (name, trades) in [("no print", minutes(0)), ("one bar", minutes(1))] {
        let missing = prints(&trades, &[], None).bars(&read(MINUTE, 1));
        let why = missing.expect_err(name).to_string();
        assert_eq!(why, "the chart holds no whole bar of it yet", "{name}");
    }
    let two = prints(&minutes(3), &[], None).bars(&read(MINUTE, 5));
    let why = two.expect_err("too few").to_string();
    assert_eq!(why, "only 2 of the 5 bars it reads are there yet");
}

#[test]
fn a_minute_with_only_a_late_print_does_not_hide_the_bars_before_it() {
    let at = |minute: i64| print(minute * MINUTE + 10_000, minute);
    let bars = prints(&[at(1), at(2), at(4), at(3), at(4)], &[], None).bars(&read(MINUTE, 1));
    let opens: Vec<i64> = (bars.expect("two bars stand before it").iter())
        .map(|bar| bar.bar.open_time / MINUTE)
        .collect();
    assert_eq!(opens, [4]);
}
