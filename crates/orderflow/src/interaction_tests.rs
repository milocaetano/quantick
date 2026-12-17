use super::super::config::DisplayGrouping;
use super::*;
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn aggression(
    id: u64,
    timestamp_ms: i64,
    price: &str,
    quantity: &str,
    side: Side,
    stored_generation: Option<u64>,
) -> Aggression {
    Aggression {
        agg_id: id,
        timestamp_ms,
        price: dec(price),
        quantity: dec(quantity),
        side,
        generation: stored_generation,
    }
}

/// A reduction keeps its id when the window slides past older ones, or
/// when its price is spelled with more decimals: the id names the
/// reduction, not where it sits in one sweep.
#[test]
fn a_reduction_keeps_its_id_when_the_window_slides() {
    let reduction = |timestamp_ms: i64, price: &str, side: RestingSide| LiquidityTransition {
        generation: 1,
        side,
        price_bucket: dec(price),
        timestamp_ms,
        before: dec("10"),
        after: dec("4"),
    };
    let wide = [
        reduction(100, "10", BookSide::Bid),
        reduction(200, "10", BookSide::Ask),
        reduction(200, "11", BookSide::Ask),
        reduction(300, "12", BookSide::Bid),
    ];
    let slid = [
        reduction(200, "11.00", BookSide::Ask),
        reduction(300, "12", BookSide::Bid),
    ];
    let ids = |events: Vec<LiquidityEvent>| -> Vec<(i64, u64)> {
        events
            .into_iter()
            .map(|event| (event.timestamp_ms, event.event_id))
            .collect()
    };
    let wide = ids(liquidity_events(&wide));
    let slid = ids(liquidity_events(&slid));
    assert_eq!(&wide[2..], &slid[..], "the same reductions, the same ids");
    let distinct: BTreeSet<u64> = wide.iter().map(|(_, id)| *id).collect();
    assert_eq!(distinct.len(), wide.len(), "no two reductions share an id");
    assert!(!distinct.contains(&0));
}

fn coverage(start_ms: i64, end_ms: Option<i64>) -> CoverageSegment {
    CoverageSegment {
        generation: 3,
        start_ms,
        end_ms,
    }
}

fn grouping() -> EffectiveGrouping {
    EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("10"))
}

fn reduction(timestamp_ms: i64, before: &str, after: &str) -> LiquidityTransition {
    LiquidityTransition {
        generation: 3,
        side: BookSide::Ask,
        price_bucket: dec("100"),
        timestamp_ms,
        before: dec(before),
        after: dec(after),
    }
}

#[test]
fn clustering_is_order_independent_and_conserves_quantity_ids_and_time() {
    let later = aggression(12, 160, "101", "3", Side::Buy, Some(999));
    let earlier = aggression(11, 100, "100", "2", Side::Buy, None);
    let clusters = cluster_aggressions([&later, &earlier], &[coverage(0, None)], grouping(), 100);
    assert_eq!(clusters.len(), 1);
    assert_eq!(clusters[0].agg_ids, [11, 12]);
    assert_eq!(clusters[0].quantity, dec("5"));
    assert_eq!(clusters[0].trade_count, 2);
    assert_eq!(clusters[0].first_timestamp_ms, 100);
    assert_eq!(clusters[0].last_timestamp_ms, 160);
    assert_eq!(clusters[0].timestamp_ms, 130);
    assert_eq!(clusters[0].generation, Some(3));
    assert_eq!(clusters[0].price, dec("100.6"));
}

#[test]
fn zero_cluster_window_preserves_raw_prints() {
    let first = aggression(1, 100, "100", "2", Side::Buy, Some(3));
    let second = aggression(2, 100, "100", "3", Side::Buy, Some(3));
    let clusters = cluster_aggressions([&first, &second], &[coverage(0, None)], grouping(), 0);
    assert_eq!(clusters.len(), 2);
    assert!(clusters.iter().all(|cluster| cluster.trade_count == 1));
    assert_eq!(
        clusters
            .iter()
            .map(|cluster| cluster.quantity)
            .sum::<Decimal>(),
        dec("5")
    );
}

/// One raw cluster per print, which is what the dust merge is handed once
/// the temporal clustering has already run.
fn raw_clusters(prints: &[Aggression]) -> Vec<AggressionCluster> {
    cluster_aggressions(prints.iter(), &[coverage(0, None)], grouping(), 0)
}

#[test]
fn dust_folds_into_one_bubble_and_conserves_quantity_ids_and_span() {
    let prints = [
        aggression(1, 100, "100", "1", Side::Buy, Some(3)),
        aggression(2, 300, "101", "2", Side::Buy, Some(3)),
        aggression(3, 500, "100", "1", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    assert_eq!(clusters.len(), 3);

    let merged = merge_dust_clusters(clusters, |_| dec("10"), 1_000);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].quantity, dec("4"));
    assert_eq!(merged[0].agg_ids, [1, 2, 3]);
    assert_eq!(merged[0].trade_count, 3);
    assert_eq!(merged[0].first_timestamp_ms, 100);
    assert_eq!(merged[0].last_timestamp_ms, 500);
    assert_eq!(merged[0].timestamp_ms, 300);
    // Quantity-weighted: (100·1 + 101·2 + 100·1) / 4.
    assert_eq!(merged[0].price, dec("100.5"));
}

#[test]
fn a_dust_merge_never_spans_more_than_its_window() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 200, "100", "1", Side::Buy, Some(3)),
        aggression(3, 900, "100", "1", Side::Buy, Some(3)),
    ];
    let merged = merge_dust_clusters(raw_clusters(&prints), |_| dec("10"), 500);
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].agg_ids, [1, 2]);
    assert_eq!(merged[1].agg_ids, [3]);
}

#[test]
fn a_readable_print_passes_through_untouched_and_splits_the_merge() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 100, "100", "50", Side::Buy, Some(3)),
        aggression(3, 200, "100", "1", Side::Buy, Some(3)),
    ];
    let merged = merge_dust_clusters(raw_clusters(&prints), |_| dec("10"), 5_000);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[1].agg_ids, [2]);
    assert_eq!(merged[1].quantity, dec("50"));
}

#[test]
fn dust_never_merges_across_side_or_price_range() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "100", "1", Side::Sell, Some(3)),
        aggression(3, 20, "110", "1", Side::Buy, Some(3)),
    ];
    let merged = merge_dust_clusters(raw_clusters(&prints), |_| dec("10"), 5_000);
    assert_eq!(merged.len(), 3);
}

#[test]
fn a_zero_window_or_threshold_draws_every_print() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "100", "1", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    assert_eq!(
        merge_dust_clusters(clusters.clone(), |_| dec("10"), 0).len(),
        2
    );
    assert_eq!(
        merge_dust_clusters(clusters, |_| Decimal::ZERO, 5_000).len(),
        2
    );
}

/// Every unit fold here happens inside one bar; the bar-boundary rule has
/// its own test below.
fn one_bar(_: &AggressionCluster) -> Option<usize> {
    Some(0)
}

#[test]
fn regions_fold_same_side_rows_and_anchor_at_the_point_of_control() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 100, "103", "2", Side::Buy, Some(3)),
        aggression(3, 200, "110", "3", Side::Buy, Some(3)),
    ];
    let folded = regionalize_clusters(raw_clusters(&prints), dec("10"), 1_000, one_bar);
    assert_eq!(folded.len(), 2);
    assert_eq!(folded[0].agg_ids, [1, 2]);
    assert_eq!(folded[0].quantity, dec("3"));
    assert_eq!(folded[0].trade_count, 2);
    assert_eq!(folded[0].price_bucket, dec("100"));
    assert_eq!(folded[0].price_span, dec("10"));
    // The point of control, not the fold-wide average: the bucket at 102
    // took 2 of the 3, so the mark anchors at that bucket's own weighted
    // price — where the volume actually traded — instead of the 102 the
    // average would land on.
    assert_eq!(folded[0].price, dec("103"));
    // A cluster alone in its region passes through untouched except for
    // the bucket, which now names the region's lower edge — that rewrite
    // is what lets the closed-bar summary key at region granularity —
    // and the span, which names the region's height.
    assert_eq!(folded[1].agg_ids, [3]);
    assert_eq!(folded[1].price, dec("110"));
    assert_eq!(folded[1].price_bucket, dec("110"));
    assert_eq!(folded[1].price_span, dec("10"));
}

#[test]
fn a_regional_poc_tie_breaks_to_the_lower_bucket() {
    let prints = [
        aggression(1, 0, "101", "2", Side::Buy, Some(3)),
        aggression(2, 100, "105", "2", Side::Buy, Some(3)),
    ];
    let folded = regionalize_clusters(raw_clusters(&prints), dec("10"), 1_000, one_bar);
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].price, dec("101"));
}

#[test]
fn regions_never_fold_across_sides() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "102", "1", Side::Sell, Some(3)),
    ];
    let folded = regionalize_clusters(raw_clusters(&prints), dec("10"), 1_000, one_bar);
    assert_eq!(folded.len(), 2);
}

#[test]
fn regions_never_fold_across_bars() {
    // Same side, same region, 200 ms apart — inside any window — but the
    // second print belongs to the next bar. One mark per bar, each
    // carrying its own bar's quantity: a fold across the boundary would
    // credit one bar with volume the neighbour traded.
    let prints = [
        aggression(1, 900, "100", "1", Side::Buy, Some(3)),
        aggression(2, 1_100, "102", "2", Side::Buy, Some(3)),
    ];
    let by_second = |cluster: &AggressionCluster| {
        Some(usize::try_from(cluster.timestamp_ms / 1_000).unwrap_or(0))
    };
    let folded = regionalize_clusters(raw_clusters(&prints), dec("10"), 5_000, by_second);
    assert_eq!(folded.len(), 2);
    assert_eq!(folded[0].quantity, dec("1"));
    assert_eq!(folded[1].quantity, dec("2"));
}

#[test]
fn a_cluster_without_a_bar_passes_through_a_regional_fold_untouched() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "102", "1", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    assert_eq!(
        regionalize_clusters(clusters.clone(), dec("10"), 1_000, |_| None),
        clusters
    );
}

#[test]
fn a_regional_fold_never_spans_more_than_its_window() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 400, "102", "1", Side::Buy, Some(3)),
        aggression(3, 2_000, "100", "1", Side::Buy, Some(3)),
    ];
    let folded = regionalize_clusters(raw_clusters(&prints), dec("10"), 1_000, one_bar);
    assert_eq!(folded.len(), 2);
    assert_eq!(folded[0].agg_ids, [1, 2]);
    assert_eq!(folded[1].agg_ids, [3]);
}

#[test]
fn a_disabled_region_fold_changes_nothing() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "102", "1", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    assert_eq!(
        regionalize_clusters(clusters.clone(), dec("10"), 0, one_bar),
        clusters
    );
    assert_eq!(
        regionalize_clusters(clusters.clone(), Decimal::ZERO, 1_000, one_bar),
        clusters
    );
}

/// The closed-bar summary is the one fold that mixes the two sides, so it
/// is the one that has to keep the arithmetic honest: nothing dropped, the
/// proportion preserved, and the reported side the one that took more.
#[test]
fn a_summary_merges_both_sides_and_keeps_the_proportion() {
    let prints = [
        aggression(1, 0, "100", "3", Side::Buy, Some(3)),
        aggression(2, 40, "100", "1", Side::Sell, Some(3)),
        aggression(3, 80, "100", "2", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    assert_eq!(clusters.len(), 3, "the tape starts as three prints");

    let summarized = summarize_clusters(clusters, |_| Some(7));
    assert_eq!(summarized.len(), 1);
    let bubble = &summarized[0];
    assert_eq!(bubble.quantity, dec("6"));
    assert_eq!(bubble.buy_quantity, dec("5"));
    assert!((bubble.buy_share() - 5.0 / 6.0).abs() < 1e-6);
    // Buyers took more, so the mark reports their side and the passive
    // side it consumed follows from that.
    assert_eq!(bubble.side, Side::Buy);
    assert_eq!(bubble.consumed_side, BookSide::Ask);
    assert_eq!(bubble.agg_ids, vec![1, 2, 3]);
    assert_eq!(bubble.trade_count, 3);
    assert_eq!(bubble.first_timestamp_ms, 0);
    assert_eq!(bubble.last_timestamp_ms, 80);
    assert_eq!(bubble.timestamp_ms, 40);

    // Reverse the sides and the reported side reverses with them.
    let mirrored = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 40, "100", "4", Side::Sell, Some(3)),
    ];
    let mirrored = summarize_clusters(raw_clusters(&mirrored), |_| Some(7));
    assert_eq!(mirrored.len(), 1);
    assert_eq!(mirrored[0].side, Side::Sell);
    assert_eq!(mirrored[0].consumed_side, BookSide::Bid);
    assert!((mirrored[0].buy_share() - 0.2).abs() < 1e-6);
}

#[test]
fn a_summary_never_crosses_a_bar_a_price_range_or_a_coverage_break() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        // Same bar and range, other side: this one joins.
        aggression(2, 10, "100", "1", Side::Sell, Some(3)),
        // Another visual range.
        aggression(3, 20, "108", "1", Side::Buy, Some(3)),
    ];
    let clusters = raw_clusters(&prints);
    // Bar index derived from the timestamp: the first two share a bar.
    let summarized = summarize_clusters(clusters.clone(), |cluster| {
        Some(usize::from(cluster.first_timestamp_ms >= 15))
    });
    assert_eq!(summarized.len(), 3 - 1, "only the shared bar+range merges");

    // Clusters the caller declines to place are the live lane's: they pass
    // through exactly as they arrived.
    let untouched = summarize_clusters(clusters.clone(), |_| None);
    assert_eq!(untouched, clusters);

    // A coverage break splits the summary even inside one bar and range.
    let across_break = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 10, "100", "1", Side::Sell, Some(3)),
    ];
    let split = summarize_clusters(
        cluster_aggressions(
            &across_break,
            &[
                coverage(0, Some(5)),
                CoverageSegment {
                    generation: 4,
                    start_ms: 5,
                    end_ms: None,
                },
            ],
            grouping(),
            0,
        ),
        |_| Some(0),
    );
    assert_eq!(split.len(), 2, "a summary must not span a recording break");
}

/// Every cluster leaves the builder single-sided, which is what lets the
/// renderer read `buy_share` as "pie or plain disc" with no second flag.
#[test]
fn a_plain_cluster_is_all_of_one_side() {
    let prints = [
        aggression(1, 0, "100", "2", Side::Buy, Some(3)),
        aggression(2, 10, "100", "3", Side::Sell, Some(3)),
    ];
    for cluster in raw_clusters(&prints) {
        match cluster.side {
            Side::Buy => {
                assert_eq!(cluster.buy_quantity, cluster.quantity);
                assert_eq!(cluster.buy_share(), 1.0);
            }
            Side::Sell => {
                assert_eq!(cluster.buy_quantity, Decimal::ZERO);
                assert_eq!(cluster.buy_share(), 0.0);
            }
        }
    }
}

#[test]
fn merging_dust_carries_its_matched_evidence_along() {
    let prints = [
        aggression(1, 0, "100", "1", Side::Buy, Some(3)),
        aggression(2, 100, "100", "1", Side::Buy, Some(3)),
    ];
    let mut clusters = raw_clusters(&prints);
    clusters[0].matched_quantity = dec("0.5");
    clusters[0].liquidity_event_ids = vec![7];
    clusters[1].matched_quantity = dec("1");
    clusters[1].liquidity_event_ids = vec![7, 9];

    let merged = merge_dust_clusters(clusters, |_| dec("10"), 5_000);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].matched_quantity, dec("1.5"));
    assert_eq!(merged[0].liquidity_event_ids, [7, 9]);
    assert_eq!(merged[0].matched_fraction(), 0.75);
}

#[test]
fn partial_and_full_reductions_have_factual_fractions() {
    let events = liquidity_events(&[reduction(100, "10", "6"), reduction(200, "6", "0")]);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].removed, dec("4"));
    assert_eq!(events[0].fraction, 0.4);
    assert!(!events[0].full_removal);
    assert_eq!(events[1].removed, dec("6"));
    assert_eq!(events[1].fraction, 1.0);
    assert!(events[1].full_removal);
}

#[test]
fn aggression_in_a_gap_is_never_associated() {
    let trade = aggression(1, 150, "100", "5", Side::Buy, Some(3));
    let mut clusters = cluster_aggressions([&trade], &[coverage(0, Some(100))], grouping(), 0);
    assert_eq!(clusters[0].generation, None);
    let mut events = liquidity_events(&[reduction(150, "5", "0")]);
    correlate_liquidity(&mut events, &mut clusters, 250);
    assert_eq!(events[0].matched_quantity, Decimal::ZERO);
    assert_eq!(events[0].evidence, LiquidityEvidence::DepthOnly);
}

#[test]
fn nearby_out_of_order_aggression_matches_but_distant_one_does_not() {
    let nearby = aggression(1, 520, "100", "3", Side::Buy, Some(999));
    let distant = aggression(2, 900, "100", "9", Side::Buy, Some(3));
    let mut clusters =
        cluster_aggressions([&distant, &nearby], &[coverage(0, None)], grouping(), 0);
    let mut events = liquidity_events(&[reduction(500, "8", "4")]);
    correlate_liquidity(&mut events, &mut clusters, 25);
    assert_eq!(events[0].matched_quantity, dec("3"));
    assert_eq!(events[0].evidence, LiquidityEvidence::AggressionAligned);
    assert_eq!(
        clusters
            .iter()
            .map(|cluster| cluster.matched_quantity)
            .sum::<Decimal>(),
        dec("3")
    );
}

#[test]
fn matching_never_double_counts_aggression_or_removed_quantity() {
    let trade = aggression(1, 150, "100", "5", Side::Buy, Some(3));
    let mut clusters = cluster_aggressions([&trade], &[coverage(0, None)], grouping(), 0);
    let mut events = liquidity_events(&[reduction(140, "10", "6"), reduction(160, "8", "4")]);
    correlate_liquidity(&mut events, &mut clusters, 50);

    let matched_events: Decimal = events.iter().map(|event| event.matched_quantity).sum();
    let matched_clusters: Decimal = clusters
        .iter()
        .map(|cluster| cluster.matched_quantity)
        .sum();
    assert_eq!(matched_events, dec("5"));
    assert_eq!(matched_clusters, dec("5"));
    assert!(
        events
            .iter()
            .all(|event| event.matched_quantity <= event.removed)
    );
    assert!(
        clusters
            .iter()
            .all(|cluster| cluster.matched_quantity <= cluster.quantity)
    );
}
