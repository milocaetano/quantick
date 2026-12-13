use super::*;
use crate::{DEFAULT_LEVEL_CAP, FootprintBuilder, Side, Trade};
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

fn ladder_capped(trades: &[Trade], group: &str, cap: usize) -> BarFootprint {
    let mut builder = FootprintBuilder::new(dec(group), cap);
    for t in trades {
        builder.push(t);
    }
    builder.close().expect("fixture pushed at least one trade")
}

fn ladder(trades: &[Trade], group: &str) -> BarFootprint {
    ladder_capped(trades, group, DEFAULT_LEVEL_CAP)
}

/// Volumes laid out as `(price, buy, sell)` rows, folded through one bar.
fn profile_of(rows: &[(&str, &str, &str)]) -> VolumeProfile {
    let mut trades = Vec::new();
    for (i, &(price, buy, sell)) in rows.iter().enumerate() {
        if dec(buy) > Decimal::ZERO {
            trades.push(trade(2 * i as u64, price, buy, Side::Buy));
        }
        if dec(sell) > Decimal::ZERO {
            trades.push(trade(2 * i as u64 + 1, price, sell, Side::Sell));
        }
    }
    VolumeProfile::merge([&ladder(&trades, "1")], DEFAULT_LEVEL_CAP).unwrap()
}

#[test]
fn merge_is_the_exact_per_bucket_sum() {
    let a = ladder(
        &[
            trade(0, "100", "1", Side::Buy),
            trade(1, "101", "2", Side::Sell),
        ],
        "1",
    );
    let b = ladder(
        &[
            trade(2, "101", "3", Side::Buy),
            trade(3, "102", "4", Side::Sell),
        ],
        "1",
    );
    let profile = VolumeProfile::merge([&a, &b], DEFAULT_LEVEL_CAP).unwrap();

    let buckets: Vec<i64> = profile.levels().keys().copied().collect();
    assert_eq!(buckets, vec![100, 101, 102]);
    assert_eq!(profile.levels()[&100].buy, dec("1"));
    assert_eq!(profile.levels()[&101].buy, dec("3"));
    assert_eq!(profile.levels()[&101].sell, dec("2"));
    assert_eq!(profile.levels()[&101].trade_count, 2);
    assert_eq!(profile.levels()[&102].sell, dec("4"));
    assert_eq!(profile.group(), dec("1"));
    assert!(!profile.is_aggregated());
    assert_eq!(profile.total_volume(), dec("10"));
    assert_eq!(profile.total_delta(), dec("-2"));
    assert_eq!(profile.max_level_volume(), dec("5"));
}

#[test]
fn merge_equals_one_builder_fed_all_trades() {
    // Exactness proof: folding trades through two bars and merging equals
    // folding them through one bar — the fold is associative.
    let trades: Vec<Trade> = (0..20u64)
        .map(|i| {
            trade(
                i,
                &format!("{}.5", 100 + (i % 7)),
                "1.25",
                if i % 3 == 0 { Side::Sell } else { Side::Buy },
            )
        })
        .collect();
    let (first, second) = trades.split_at(11);

    let split = VolumeProfile::merge(
        [&ladder(first, "0.5"), &ladder(second, "0.5")],
        DEFAULT_LEVEL_CAP,
    )
    .unwrap();
    let whole = VolumeProfile::merge([&ladder(&trades, "0.5")], DEFAULT_LEVEL_CAP).unwrap();

    assert_eq!(split.levels(), whole.levels());
    assert_eq!(split.group(), whole.group());
}

#[test]
fn merge_with_divergent_doublings_lands_on_the_coarsest_group() {
    // `capped` doubled once (cap 4, six levels); `fine` did not.
    let capped_trades: Vec<Trade> = (0..6u64)
        .map(|i| trade(i, &format!("{}", 100 + i), "1", Side::Buy))
        .collect();
    let capped = ladder_capped(&capped_trades, "1", 4);
    assert!(capped.is_aggregated());

    let fine = ladder(
        &[
            trade(10, "101", "2", Side::Sell),
            trade(11, "103", "3", Side::Sell),
        ],
        "1",
    );

    let profile = VolumeProfile::merge([&capped, &fine], DEFAULT_LEVEL_CAP).unwrap();
    assert_eq!(profile.group(), dec("2"));
    assert!(profile.is_aggregated());
    // Totals are conserved under the fold.
    assert_eq!(profile.total_volume(), dec("11"));
    // 101 -> bucket 50, 103 -> bucket 51 under group 2.
    assert_eq!(profile.levels()[&50].sell, dec("2"));
    assert_eq!(profile.levels()[&51].sell, dec("3"));
}

#[test]
fn merge_refuses_empty_and_incompatible_base_groups() {
    assert!(VolumeProfile::merge([], DEFAULT_LEVEL_CAP).is_none());

    let a = ladder(&[trade(0, "100", "1", Side::Buy)], "1");
    let b = ladder(&[trade(1, "100", "1", Side::Buy)], "0.5");
    assert!(VolumeProfile::merge([&a, &b], DEFAULT_LEVEL_CAP).is_none());
}

#[test]
fn merge_past_the_cap_coarsens_and_says_so() {
    let a = ladder(
        &(0..4u64)
            .map(|i| trade(i, &format!("{}", 100 + i), "1", Side::Buy))
            .collect::<Vec<_>>(),
        "1",
    );
    let b = ladder(
        &(0..4u64)
            .map(|i| trade(10 + i, &format!("{}", 104 + i), "1", Side::Sell))
            .collect::<Vec<_>>(),
        "1",
    );
    // Eight distinct rows over a cap of 4 force one doubling.
    let profile = VolumeProfile::merge([&a, &b], 4).unwrap();
    assert!(profile.is_aggregated());
    assert_eq!(profile.group(), dec("2"));
    assert_eq!(profile.levels().len(), 4);
    assert_eq!(profile.total_volume(), dec("8"));
}

#[test]
fn poc_ties_break_toward_the_lowest_bucket() {
    let profile = profile_of(&[("10", "3", "0"), ("11", "0", "2"), ("12", "0", "3")]);
    assert_eq!(profile.poc(), Some(10));
}

#[test]
fn value_area_on_a_symmetric_ladder() {
    // 1 / 4 / 10 / 4 / 1: POC row is 10 of 20; 70% needs 14. The pairs tie, the tie expands
    // downward and the first row below (4) completes the fraction, stopping mid-pair.
    let profile = profile_of(&[
        ("10", "1", "0"),
        ("11", "4", "0"),
        ("12", "10", "0"),
        ("13", "4", "0"),
        ("14", "1", "0"),
    ]);
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 12,
            vah: 12,
            val: 11
        }
    );
}

#[test]
fn value_area_expands_one_sided_when_the_poc_sits_at_the_top() {
    let profile = profile_of(&[
        ("10", "1", "0"),
        ("11", "2", "0"),
        ("12", "3", "0"),
        ("13", "10", "0"),
    ]);
    // 70% of 16 is 11.2: POC (10) then the pair below adds 3 -> 13.
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 13,
            vah: 13,
            val: 12
        }
    );
}

#[test]
fn value_area_of_a_single_row_is_that_row() {
    let profile = profile_of(&[("10", "5", "5")]);
    assert_eq!(
        profile.value_area(dec("0.70")).unwrap(),
        ValueArea {
            poc: 10,
            vah: 10,
            val: 10
        }
    );
}

#[test]
fn value_area_tie_between_pairs_expands_downward() {
    // Pairs around the POC are exactly equal (2+3 both sides); the tie
    // must go to the pair below, mirroring the POC's own tie rule.
    let profile = profile_of(&[
        ("10", "2", "0"),
        ("11", "3", "0"),
        ("12", "10", "0"),
        ("13", "3", "0"),
        ("14", "2", "0"),
    ]);
    // 70% of 20 is 14: POC (10) + one row below (3) reaches 13, the next
    // (2) reaches 15 — all below, nothing above.
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 12,
            vah: 12,
            val: 10
        }
    );
}

#[test]
fn value_area_at_full_fraction_covers_every_printed_row() {
    let profile = profile_of(&[
        ("10", "1", "0"),
        ("12", "5", "0"),
        ("20", "1", "0"), // far gap: printed rows only, gaps cost nothing
    ]);
    let area = profile.value_area(dec("1")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 12,
            vah: 20,
            val: 10
        }
    );
}

#[test]
fn value_area_does_not_annex_clusters_across_price_gaps() {
    // 21 units total, 70% needs 14.7. An isolated cluster at 500 must not outbid the row at 100
    // holding 4x the volume of the row included, dragging the VAH 400 buckets up.
    let profile = profile_of(&[
        ("100", "4", "0"),
        ("101", "10", "0"),
        ("102", "1", "0"),
        ("500", "6", "0"),
    ]);
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 101,
            vah: 102,
            val: 100
        }
    );
}

#[test]
fn value_area_gap_side_loses_to_a_printed_neighbor() {
    // The pair above the POC is pure gap; the row directly below wins the
    // comparison even though the far cluster holds more volume than it.
    let profile = profile_of(&[("100", "4", "0"), ("101", "10", "0"), ("500", "6", "0")]);
    // 70% of 20 is 14: POC (10) + the row at 100 (4) completes it.
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 101,
            vah: 101,
            val: 100
        }
    );
}

#[test]
fn value_area_pair_scans_past_a_hole_to_its_printed_second_bucket() {
    // Below the POC the pair is (99: gap, 98: printed) — the pair's
    // volume sits in its second bucket and must still be reachable.
    let profile = profile_of(&[("98", "6", "0"), ("100", "10", "0"), ("101", "2", "0")]);
    // 70% of 18 is 12.6: POC (10), pair below (6) beats pair above (2),
    // 99 is skipped as a gap and 98 completes the fraction.
    let area = profile.value_area(dec("0.70")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 100,
            vah: 100,
            val: 98
        }
    );
}

#[test]
fn value_area_terminates_across_an_astronomical_gap() {
    // The loop must be bounded by printed rows, not by price distance:
    // covering everything requires crossing a billion-bucket gap, and the
    // jump must land on the printed row in one step.
    let profile = profile_of(&[("0", "10", "0"), ("1000000000", "3", "0")]);
    let area = profile.value_area(dec("1")).unwrap();
    assert_eq!(
        area,
        ValueArea {
            poc: 0,
            vah: 1_000_000_000,
            val: 0
        }
    );
}

#[test]
fn value_area_none_only_on_an_empty_profile() {
    let profile = profile_of(&[("10", "1", "0")]);
    assert!(profile.value_area(dec("0.70")).is_some());
    // An empty profile cannot be built through merge (empty input is
    // `None`), so `value_area` has no empty case to answer — asserted
    // here through the merge contract.
    assert!(VolumeProfile::merge([], DEFAULT_LEVEL_CAP).is_none());
}

#[test]
fn absurd_quantities_saturate_instead_of_panicking() {
    let mut builder = FootprintBuilder::new(dec("1"), DEFAULT_LEVEL_CAP);
    builder.push(&Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: dec("100"),
        quantity: Decimal::MAX,
        side: Side::Buy,
    });
    let a = builder.close().unwrap();
    let b = ladder(&[trade(1, "100", "1", Side::Buy)], "1");

    let profile = VolumeProfile::merge([&a, &b], DEFAULT_LEVEL_CAP).unwrap();
    assert_eq!(profile.levels()[&100].buy, Decimal::MAX);
    assert_eq!(profile.total_volume(), Decimal::MAX);
    // The value area over a saturated total still answers.
    assert!(profile.value_area(dec("0.70")).is_some());
}
