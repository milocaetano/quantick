//! The bisected correlation allocates exactly what a scan of every
//! compatible cluster allocated, on a busy tape with long and overlapping
//! clusters, full ties and both sides of several buckets.
use super::*;

/// The former allocation: every cluster of the key, scanned per reduction.
fn correlate_by_scan(
    events: &mut [LiquidityEvent],
    clusters: &mut [AggressionCluster],
    correlation_ms: i64,
) {
    let correlation_ms = correlation_ms.max(0);
    let mut compatible: BTreeMap<MatchKey, Vec<usize>> = BTreeMap::new();
    for (index, cluster) in clusters.iter().enumerate() {
        let Some(generation) = cluster.generation else {
            continue;
        };
        compatible
            .entry(MatchKey {
                generation,
                passive_side: side_key(cluster.consumed_side),
                price_bucket: cluster.price_bucket,
            })
            .or_default()
            .push(index);
    }
    let mut order: Vec<usize> = (0..events.len()).collect();
    order.sort_by_key(|&index| (events[index].timestamp_ms, events[index].event_id));
    for event_index in order {
        let event_ms = events[event_index].timestamp_ms;
        let key = MatchKey {
            generation: events[event_index].generation,
            passive_side: side_key(events[event_index].side),
            price_bucket: events[event_index].price_bucket,
        };
        let Some(candidates) = compatible.get(&key) else {
            continue;
        };
        let mut remaining = events[event_index].removed;
        while remaining > Decimal::ZERO {
            let best = candidates
                .iter()
                .copied()
                .filter(|&index| {
                    clusters[index].quantity > clusters[index].matched_quantity
                        && cluster_distance_ms(event_ms, &clusters[index]) <= correlation_ms
                })
                .min_by(|&a, &b| {
                    cluster_distance_ms(event_ms, &clusters[a])
                        .cmp(&cluster_distance_ms(event_ms, &clusters[b]))
                        .then_with(|| {
                            clusters[a]
                                .first_timestamp_ms
                                .cmp(&clusters[b].first_timestamp_ms)
                        })
                        .then_with(|| clusters[a].agg_id.cmp(&clusters[b].agg_id))
                });
            let Some(index) = best else {
                break;
            };
            let allocation =
                remaining.min(clusters[index].quantity - clusters[index].matched_quantity);
            events[event_index].matched_quantity += allocation;
            clusters[index].matched_quantity += allocation;
            remaining -= allocation;
            if !clusters[index]
                .liquidity_event_ids
                .contains(&events[event_index].event_id)
            {
                clusters[index]
                    .liquidity_event_ids
                    .push(events[event_index].event_id);
            }
        }
        events[event_index].matched_fraction = decimal_fraction(
            events[event_index].matched_quantity,
            events[event_index].removed,
        );
        if events[event_index].matched_quantity > Decimal::ZERO {
            events[event_index].evidence = LiquidityEvidence::AggressionAligned;
        }
    }
}

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

fn cluster(random: &mut Lcg, agg_id: u64) -> AggressionCluster {
    let first_timestamp_ms = i64::try_from(random.below(20_000)).unwrap();
    // Mostly short, some spanning seconds, so a long early cluster can still
    // reach an event long after later-starting ones stopped reaching it.
    let span = if random.below(10) == 0 { 3_000 } else { 120 };
    let last_timestamp_ms = first_timestamp_ms + i64::try_from(random.below(span)).unwrap();
    let side = if random.below(2) == 0 {
        Side::Buy
    } else {
        Side::Sell
    };
    let quantity = Decimal::from(1 + random.below(9));
    AggressionCluster {
        // Repeated ids and starts make full ties.
        agg_id: agg_id / 2,
        agg_ids: vec![agg_id],
        generation: Some(1 + random.below(2)),
        side,
        consumed_side: consumed_side(side),
        price_bucket: Decimal::from(100 + random.below(3)),
        price_span: Decimal::ONE,
        quantity,
        buy_quantity: if side == Side::Buy {
            quantity
        } else {
            Decimal::ZERO
        },
        price: Decimal::from(100),
        timestamp_ms: first_timestamp_ms,
        timestamp_quantity: Decimal::ZERO,
        first_timestamp_ms,
        last_timestamp_ms,
        trade_count: 1,
        matched_quantity: Decimal::ZERO,
        liquidity_event_ids: Vec::new(),
    }
}

fn reduction(random: &mut Lcg) -> LiquidityTransition {
    let before = Decimal::from(1 + random.below(30));
    LiquidityTransition {
        generation: 1 + random.below(2),
        side: if random.below(2) == 0 {
            BookSide::Bid
        } else {
            BookSide::Ask
        },
        price_bucket: Decimal::from(100 + random.below(3)),
        timestamp_ms: i64::try_from(random.below(21_000)).unwrap(),
        before,
        after: before - Decimal::from(1 + random.below(before.to_u64().unwrap())),
    }
}

#[test]
fn bisected_correlation_allocates_what_a_full_scan_did() {
    for seed in 0..20 {
        let mut random = Lcg(seed);
        let clusters: Vec<_> = (0..1_500).map(|id| cluster(&mut random, id)).collect();
        let transitions: Vec<_> = (0..1_200).map(|_| reduction(&mut random)).collect();
        for correlation_ms in [0, 25, 250, 5_000] {
            let (mut fast, mut scanned) = (clusters.clone(), clusters.clone());
            let mut fast_events = liquidity_events(&transitions);
            let mut scanned_events = fast_events.clone();
            correlate_liquidity(&mut fast_events, &mut fast, correlation_ms);
            correlate_by_scan(&mut scanned_events, &mut scanned, correlation_ms);
            assert_eq!(
                fast_events, scanned_events,
                "seed {seed} reach {correlation_ms}"
            );
            assert_eq!(fast, scanned, "seed {seed} reach {correlation_ms}");
            assert!(
                fast_events
                    .iter()
                    .any(|event| event.matched_quantity > Decimal::ZERO),
                "the fixture matches something"
            );
        }
    }
}

/// Matching only the reductions a cluster can reach leaves each reduction and
/// each cluster as matching all of them does.
#[test]
fn reductions_out_of_reach_change_no_match() {
    for seed in 0..20 {
        let mut random = Lcg(seed);
        let clusters: Vec<_> = (0..60).map(|id| cluster(&mut random, id)).collect();
        let transitions: Vec<_> = (0..1_200).map(|_| reduction(&mut random)).collect();
        for correlation_ms in [0, 25, 250, 5_000] {
            let (mut every, mut reached) = (clusters.clone(), clusters.clone());
            let mut every_event = liquidity_events(&transitions);
            let in_reach = matchable(&clusters, correlation_ms);
            let mut reached_events = every_event.clone();
            reached_events.retain(in_reach);
            correlate_liquidity(&mut every_event, &mut every, correlation_ms);
            correlate_liquidity(&mut reached_events, &mut reached, correlation_ms);
            let name = format!("seed {seed} reach {correlation_ms}");
            assert!(reached_events.len() < every_event.len(), "{name}");
            assert_eq!(every, reached, "{name}");
            let matched = |events: Vec<LiquidityEvent>| -> Vec<LiquidityEvent> {
                let taken = |event: &LiquidityEvent| event.matched_quantity > Decimal::ZERO;
                events.into_iter().filter(taken).collect()
            };
            assert_eq!(matched(every_event), matched(reached_events), "{name}");
        }
    }
}
