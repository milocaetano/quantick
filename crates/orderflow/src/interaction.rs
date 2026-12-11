//! Pure aggression clustering and non-causal liquidity interaction evidence.
//!
//! A compatible aggressive print can be aligned with a displayed-liquidity
//! reduction, but neither the depth stream nor aggregate trades identify
//! cancellation versus execution causally. The vocabulary here deliberately
//! remains factual: matched aggression evidence or depth-only reduction.

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::Side;
use quantick_orderbook::BookSide;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::grouping::{EffectiveGrouping, LiquidityTransition, bucket_for_price};
use super::history::{Aggression, AggressorSide, CoverageSegment, RestingSide};

/// Evidence available beside a displayed-liquidity reduction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiquidityEvidence {
    /// Compatible aggressive quantity exists near the factual depth reduction.
    AggressionAligned,
    /// Only the factual before/after depth observation is available.
    DepthOnly,
}

/// One deterministic cluster of compatible aggressive prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggressionCluster {
    /// Stable representative id (the first id in deterministic time order).
    pub agg_id: u64,
    /// Every aggregate-trade id represented by this cluster.
    pub agg_ids: Vec<u64>,
    /// Coverage generation derived from exchange timestamp, if available.
    pub generation: Option<u64>,
    /// Taker side.
    pub side: AggressorSide,
    /// Passive side compatible with the print.
    pub consumed_side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Exact price height this cluster's range covers, starting at
    /// [`price_bucket`](Self::price_bucket): one visual row for a plain
    /// cluster, the whole region for a regional fold. Range-drawing consumers read this
    /// instead of assuming one row.
    pub price_span: Decimal,
    /// Exact summed execution quantity.
    pub quantity: Decimal,
    /// The share of [`quantity`](Self::quantity) taken by buyers; the rest was
    /// taken by sellers.
    /// One-sided (all or none) until [`summarize_clusters`] puts both sides in one mark.
    pub buy_quantity: Decimal,
    /// Quantity-weighted execution price.
    pub price: Decimal,
    /// Deterministic visual timestamp centered in the cluster interval.
    pub timestamp_ms: i64,
    /// Exact sum of execution timestamp multiplied by execution quantity.
    /// Dividing by `quantity` preserves a fractional-millisecond mean.
    pub timestamp_quantity: Decimal,
    pub first_timestamp_ms: i64,
    pub last_timestamp_ms: i64,
    pub trade_count: usize,
    /// Quantity conservatively allocated to compatible liquidity reductions.
    pub matched_quantity: Decimal,
    /// Event ids receiving at least part of this cluster's quantity.
    pub liquidity_event_ids: Vec<u64>,
}

impl AggressionCluster {
    /// Fraction of this bubble's exact quantity aligned with reductions.
    #[must_use]
    pub fn matched_fraction(&self) -> f32 {
        decimal_fraction(self.matched_quantity, self.quantity)
    }

    /// `[0,1]` share of this bubble's quantity that buyers took.
    ///
    /// Exactly `1.0` or `0.0` on a single-sided bubble, which is what lets the
    /// renderer tell a pie from a plain disc without a second flag.
    #[must_use]
    pub fn buy_share(&self) -> f32 {
        decimal_fraction(self.buy_quantity, self.quantity)
    }
}

/// One factual liquidity reduction before projection into chart coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct LiquidityEvent {
    /// Deterministic id of the reduction itself ([`liquidity_events`]): the
    /// same reduction keeps it in every window, frame and half it is drawn in.
    pub event_id: u64,
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    pub timestamp_ms: i64,
    /// Displayed quantity immediately before the reduction.
    pub before: Decimal,
    /// Displayed quantity immediately after the reduction.
    pub after: Decimal,
    /// Exact factual reduction (`before - after`).
    pub removed: Decimal,
    /// Reduction divided by `before`.
    pub fraction: f32,
    /// Whether the displayed visual range became empty.
    pub full_removal: bool,
    /// Exact compatible aggression quantity allocated to this event.
    pub matched_quantity: Decimal,
    /// Matched quantity divided by the factual reduction.
    pub matched_fraction: f32,
    /// Available evidence, without a causal execution/cancellation claim.
    pub evidence: LiquidityEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ClusterKey {
    generation: Option<u64>,
    side: u8,
    price_bucket: Decimal,
}

#[derive(Debug)]
struct ClusterBuilder {
    key: ClusterKey,
    side: AggressorSide,
    first_timestamp_ms: i64,
    last_timestamp_ms: i64,
    quantity: Decimal,
    price_quantity: Decimal,
    timestamp_quantity: Decimal,
    first_price: Decimal,
    price_span: Decimal,
    agg_ids: Vec<u64>,
}

impl ClusterBuilder {
    fn new(
        trade: &Aggression,
        generation: Option<u64>,
        price_bucket: Decimal,
        price_span: Decimal,
    ) -> ClusterBuilder {
        ClusterBuilder {
            key: ClusterKey {
                generation,
                side: aggressor_side_key(trade.side),
                price_bucket,
            },
            side: trade.side,
            first_timestamp_ms: trade.timestamp_ms,
            last_timestamp_ms: trade.timestamp_ms,
            quantity: trade.quantity,
            price_quantity: trade.price * trade.quantity,
            timestamp_quantity: Decimal::from(trade.timestamp_ms) * trade.quantity,
            first_price: trade.price,
            price_span,
            agg_ids: vec![trade.agg_id],
        }
    }

    fn push(&mut self, trade: &Aggression) {
        self.last_timestamp_ms = self.last_timestamp_ms.max(trade.timestamp_ms);
        self.quantity += trade.quantity;
        self.price_quantity += trade.price * trade.quantity;
        self.timestamp_quantity += Decimal::from(trade.timestamp_ms) * trade.quantity;
        self.agg_ids.push(trade.agg_id);
    }

    fn finish(self) -> AggressionCluster {
        let price = if self.quantity > Decimal::ZERO {
            self.price_quantity / self.quantity
        } else {
            self.first_price
        };
        let timestamp_ms = self.first_timestamp_ms.saturating_add(
            self.last_timestamp_ms
                .saturating_sub(self.first_timestamp_ms)
                / 2,
        );
        let buy_quantity = match self.side {
            AggressorSide::Buy => self.quantity,
            AggressorSide::Sell => Decimal::ZERO,
        };
        AggressionCluster {
            agg_id: self.agg_ids[0],
            agg_ids: self.agg_ids,
            generation: self.key.generation,
            side: self.side,
            consumed_side: consumed_side(self.side),
            price_bucket: self.key.price_bucket,
            price_span: self.price_span,
            quantity: self.quantity,
            buy_quantity,
            price,
            timestamp_ms,
            timestamp_quantity: self.timestamp_quantity,
            first_timestamp_ms: self.first_timestamp_ms,
            last_timestamp_ms: self.last_timestamp_ms,
            trade_count: 0, // Filled from the preserved id vector below.
            matched_quantity: Decimal::ZERO,
            liquidity_event_ids: Vec::new(),
        }
        .with_trade_count()
    }
}

trait WithTradeCount {
    fn with_trade_count(self) -> Self;
}

impl WithTradeCount for AggressionCluster {
    fn with_trade_count(mut self) -> Self {
        self.trade_count = self.agg_ids.len();
        self
    }
}

/// Resolve the honest coverage generation for an exchange timestamp.
///
/// The stored generation on an asynchronously observed trade is intentionally
/// not trusted for correlation; out-of-order delivery can make it stale.
#[must_use]
pub fn generation_at(timestamp_ms: i64, coverage: &[CoverageSegment]) -> Option<u64> {
    coverage
        .iter()
        .find(|segment| {
            timestamp_ms >= segment.start_ms
                && segment.end_ms.is_none_or(|end_ms| timestamp_ms < end_ms)
        })
        .map(|segment| segment.generation)
}

/// Cluster aggressive prints by taker side, visual range, coverage and time.
///
/// `cluster_ms == 0` is raw mode. Otherwise a cluster is anchored at its first
/// trade and never spans more than the requested window, avoiding order- or
/// chain-dependent grouping.
#[must_use]
pub fn cluster_aggressions<'a>(
    aggressions: impl IntoIterator<Item = &'a Aggression>,
    coverage: &[CoverageSegment],
    grouping: EffectiveGrouping,
    cluster_ms: i64,
) -> Vec<AggressionCluster> {
    let cluster_ms = cluster_ms.max(0);
    let mut trades: Vec<(&Aggression, ClusterKey)> = aggressions
        .into_iter()
        .map(|trade| {
            let key = ClusterKey {
                generation: generation_at(trade.timestamp_ms, coverage),
                side: aggressor_side_key(trade.side),
                price_bucket: bucket_for_price(trade.price, grouping),
            };
            (trade, key)
        })
        .collect();
    trades.sort_by(|(a, a_key), (b, b_key)| {
        a_key
            .cmp(b_key)
            .then_with(|| a.timestamp_ms.cmp(&b.timestamp_ms))
            .then_with(|| a.agg_id.cmp(&b.agg_id))
    });

    let mut clusters = Vec::new();
    let mut current: Option<ClusterBuilder> = None;
    for (trade, key) in trades {
        let joins = current.as_ref().is_some_and(|cluster| {
            cluster_ms > 0
                && cluster.key == key
                && trade
                    .timestamp_ms
                    .saturating_sub(cluster.first_timestamp_ms)
                    <= cluster_ms
        });
        if joins {
            current
                .as_mut()
                .expect("join decision requires a current cluster")
                .push(trade);
            continue;
        }
        if let Some(cluster) = current.take() {
            clusters.push(cluster.finish());
        }
        current = Some(ClusterBuilder::new(
            trade,
            key.generation,
            key.price_bucket,
            grouping.bucket_width,
        ));
    }
    if let Some(cluster) = current {
        clusters.push(cluster.finish());
    }

    clusters.sort_by(|a, b| {
        a.first_timestamp_ms
            .cmp(&b.first_timestamp_ms)
            .then_with(|| a.last_timestamp_ms.cmp(&b.last_timestamp_ms))
            .then_with(|| aggressor_side_key(a.side).cmp(&aggressor_side_key(b.side)))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
            .then_with(|| a.agg_id.cmp(&b.agg_id))
    });
    clusters
}

/// Accumulator folding several clusters into one bubble.
///
/// Both folds (dust merge and closed-bar summary) sum the same things the same way;
/// only the grouping key and admission rule differ, so those stay with the callers.
#[derive(Debug)]
struct ClusterFold {
    cluster: AggressionCluster,
    price_quantity: Decimal,
    /// Per original price bucket: summed quantity and price-weighted quantity.
    ///
    /// Only the regional finisher reads it, to anchor a regional bubble at the point of
    /// control. `BTreeMap` so the deterministic tie-break (lowest bucket wins) is free;
    /// the dust and summary folds accumulate one entry and ignore it.
    buckets: std::collections::BTreeMap<Decimal, (Decimal, Decimal)>,
    count: usize,
}

impl ClusterFold {
    fn new(cluster: AggressionCluster) -> ClusterFold {
        let price_quantity = cluster.price * cluster.quantity;
        let mut buckets = std::collections::BTreeMap::new();
        buckets.insert(cluster.price_bucket, (cluster.quantity, price_quantity));
        ClusterFold {
            cluster,
            price_quantity,
            buckets,
            count: 1,
        }
    }

    /// The cluster this fold is anchored at, before anything was folded in.
    fn anchor(&self) -> &AggressionCluster {
        &self.cluster
    }

    fn push(&mut self, other: AggressionCluster) {
        if self.cluster.generation != other.generation {
            self.cluster.generation = None;
        }
        let other_price_quantity = other.price * other.quantity;
        self.price_quantity += other_price_quantity;
        let entry = self
            .buckets
            .entry(other.price_bucket)
            .or_insert((Decimal::ZERO, Decimal::ZERO));
        entry.0 += other.quantity;
        entry.1 += other_price_quantity;
        self.cluster.quantity += other.quantity;
        self.cluster.timestamp_quantity += other.timestamp_quantity;
        self.cluster.buy_quantity += other.buy_quantity;
        self.cluster.matched_quantity += other.matched_quantity;
        self.cluster.price_span = self.cluster.price_span.max(other.price_span);
        self.cluster.agg_ids.extend(other.agg_ids);
        self.cluster
            .liquidity_event_ids
            .extend(other.liquidity_event_ids);
        self.cluster.first_timestamp_ms = self
            .cluster
            .first_timestamp_ms
            .min(other.first_timestamp_ms);
        self.cluster.last_timestamp_ms =
            self.cluster.last_timestamp_ms.max(other.last_timestamp_ms);
        self.count += 1;
    }

    fn finish(mut self) -> AggressionCluster {
        // A lone cluster is returned exactly as it arrived: merging must be
        // invisible where there was nothing to merge.
        if self.count == 1 {
            return self.cluster;
        }
        if self.cluster.quantity > Decimal::ZERO {
            self.cluster.price = self.price_quantity / self.cluster.quantity;
        }
        // The side a mixed bubble reports is the one that took more. A tie
        // keeps the anchor's side, which is deterministic because the caller
        // sorted the input.
        let sell_quantity = self.cluster.quantity - self.cluster.buy_quantity;
        if self.cluster.buy_quantity > sell_quantity {
            self.cluster.side = AggressorSide::Buy;
        } else if sell_quantity > self.cluster.buy_quantity {
            self.cluster.side = AggressorSide::Sell;
        }
        self.cluster.consumed_side = consumed_side(self.cluster.side);
        self.cluster.timestamp_ms = self.cluster.first_timestamp_ms.saturating_add(
            self.cluster
                .last_timestamp_ms
                .saturating_sub(self.cluster.first_timestamp_ms)
                / 2,
        );
        self.cluster.agg_ids.sort_unstable();
        self.cluster.agg_ids.dedup();
        self.cluster.liquidity_event_ids.sort_unstable();
        self.cluster.liquidity_event_ids.dedup();
        self.cluster.trade_count = self.cluster.agg_ids.len();
        if let Some(first) = self.cluster.agg_ids.first() {
            self.cluster.agg_id = *first;
        }
        self.cluster
    }

    /// Finish as one regional bubble: anchored at the point of control, spread
    /// over the whole region.
    ///
    /// The anchor is the member bucket that took the most quantity (lowest bucket on a
    /// tie), at its own volume-weighted price: the fold-wide average of a bimodal region
    /// lands in the hole between two defended levels, where nothing traded.
    fn finish_regional(self, region_width: Decimal) -> AggressionCluster {
        let mut poc: Option<(Decimal, Decimal)> = None;
        for &(bucket_quantity, bucket_price_quantity) in self.buckets.values() {
            if poc.is_none_or(|(best, _)| bucket_quantity > best) {
                poc = Some((bucket_quantity, bucket_price_quantity));
            }
        }
        let region_bucket = self
            .buckets
            .first_key_value()
            .map(|(&bucket, _)| (bucket / region_width).floor() * region_width);
        let mut cluster = self.finish();
        if let Some((quantity, price_quantity)) = poc
            && quantity > Decimal::ZERO
        {
            cluster.price = price_quantity / quantity;
        }
        if let Some(region_bucket) = region_bucket {
            cluster.price_bucket = region_bucket;
        }
        cluster.price_span = region_width;
        cluster
    }
}

/// One sorted, anchored-window, keyed fold — the single loop behind the dust
/// merge, the regional fold and the closed-bar summary.
///
/// `key_of` decides what may fold together; a `None` key passes the cluster
/// through untouched (the summary's live-lane rule). `stands_alone` lets a
/// cluster refuse to fold while still closing any open fold of its key — the
/// dust merge's contiguity rule. A fold is anchored at its first cluster and
/// never spans more than `window_ms`. `finish` turns each completed fold into
/// its bubble.
fn fold_clusters<K: Ord>(
    clusters: Vec<AggressionCluster>,
    key_of: impl Fn(&AggressionCluster) -> Option<K>,
    stands_alone: impl Fn(&AggressionCluster) -> bool,
    window_ms: i64,
    finish: impl Fn(ClusterFold) -> AggressionCluster,
) -> Vec<AggressionCluster> {
    let mut merged: Vec<AggressionCluster> = Vec::with_capacity(clusters.len());
    let mut keyed: Vec<(K, AggressionCluster)> = Vec::with_capacity(clusters.len());
    for cluster in clusters {
        match key_of(&cluster) {
            Some(key) => keyed.push((key, cluster)),
            None => merged.push(cluster),
        }
    }
    keyed.sort_by(|(a_key, a), (b_key, b)| {
        a_key
            .cmp(b_key)
            .then_with(|| a.first_timestamp_ms.cmp(&b.first_timestamp_ms))
            .then_with(|| a.agg_id.cmp(&b.agg_id))
    });

    let mut open: Option<(K, ClusterFold)> = None;
    for (key, cluster) in keyed {
        if stands_alone(&cluster) {
            if let Some((_, pending)) = open.take() {
                merged.push(finish(pending));
            }
            merged.push(cluster);
            continue;
        }
        let accepts = open.as_ref().is_some_and(|(open_key, pending)| {
            *open_key == key
                && cluster
                    .last_timestamp_ms
                    .saturating_sub(pending.anchor().first_timestamp_ms)
                    <= window_ms
        });
        match open.as_mut() {
            Some((_, pending)) if accepts => pending.push(cluster),
            _ => {
                if let Some((_, pending)) = open.replace((key, ClusterFold::new(cluster))) {
                    merged.push(finish(pending));
                }
            }
        }
    }
    if let Some((_, pending)) = open {
        merged.push(finish(pending));
    }

    sort_clusters(&mut merged);
    merged
}

/// Fold every cluster sharing a key into one, however far apart in time:
/// the volume dots' fold, whose key already holds the window. It sums what
/// every fold sums (quantity, the bought share, matched evidence, ids), so matched
/// evidence survives. A cluster with no key passes through untouched.
pub(crate) fn fold_by_key<K: Ord>(
    clusters: Vec<AggressionCluster>,
    key_of: impl Fn(&AggressionCluster) -> Option<K>,
) -> Vec<AggressionCluster> {
    fold_clusters(clusters, key_of, |_| false, i64::MAX, ClusterFold::finish)
}

/// Deterministic order every clustering and folding step emits its result in.
///
/// The projection restores it after clustering the live lane and history separately:
/// iteration order must never leak into what the chart draws.
pub fn sort_clusters(clusters: &mut [AggressionCluster]) {
    clusters.sort_by(cluster_order);
}

/// The order [`sort_clusters`] puts two clusters in.
pub(crate) fn cluster_order(a: &AggressionCluster, b: &AggressionCluster) -> std::cmp::Ordering {
    a.first_timestamp_ms
        .cmp(&b.first_timestamp_ms)
        .then_with(|| a.last_timestamp_ms.cmp(&b.last_timestamp_ms))
        .then_with(|| aggressor_side_key(a.side).cmp(&aggressor_side_key(b.side)))
        .then_with(|| a.price_bucket.cmp(&b.price_bucket))
        .then_with(|| a.agg_id.cmp(&b.agg_id))
}

/// Fold prints too small to draw as anything but a dot into one bubble per
/// visual price range.
///
/// The bulk of a busy tape is dust at the minimum radius; folded, it becomes one mark
/// carrying the same exact quantity.
///
/// A merge is anchored at its first cluster and never spans more than `window_ms`;
/// a cluster above `dust_quantity` passes through untouched and closes any open merge,
/// so a merged bubble is always contiguous in time. Quantities, ids and matched
/// evidence are summed and `trade_count` still reports every aggregate trade.
#[must_use]
pub fn merge_dust_clusters(
    clusters: Vec<AggressionCluster>,
    dust_quantity: Decimal,
    window_ms: i64,
) -> Vec<AggressionCluster> {
    if dust_quantity <= Decimal::ZERO || window_ms <= 0 {
        return clusters;
    }
    fold_clusters(
        clusters,
        |cluster| {
            Some(ClusterKey {
                generation: cluster.generation,
                side: aggressor_side_key(cluster.side),
                price_bucket: cluster.price_bucket,
            })
        },
        |cluster| cluster.quantity >= dust_quantity,
        window_ms,
        ClusterFold::finish,
    )
}

/// Fold same-side clusters landing in one price region into a single bubble.
///
/// A region is `region_width` tall (whole visual rows); a fold is anchored at its first
/// cluster and never spans more than `window_ms`, like the dust merge, but *every*
/// cluster folds, so a dense tape reads as pressure on a price area.
///
/// Side stays in the key: a buy and a sell region at the same prices stay two marks,
/// because one covering the other is the absorption read. The bar stays in the key
/// too: tick bars close in seconds, and a fold crossing a bar boundary would credit
/// its quantity to the wrong bar. Clusters `bar_of` declines pass through untouched.
/// Each fold anchors at its point of control (`ClusterFold::finish_regional`). Run
/// after evidence association: sums are exact and folding moves no evidence.
///
/// `window_ms <= 0` or a non-positive `region_width` folds nothing.
#[must_use]
pub fn regionalize_clusters(
    clusters: Vec<AggressionCluster>,
    region_width: Decimal,
    window_ms: i64,
    bar_of: impl Fn(&AggressionCluster) -> Option<usize>,
) -> Vec<AggressionCluster> {
    if region_width <= Decimal::ZERO || window_ms <= 0 {
        return clusters;
    }
    fold_clusters(
        clusters,
        |cluster| {
            bar_of(cluster).map(|bar_index| {
                (
                    bar_index,
                    cluster.generation,
                    aggressor_side_key(cluster.side),
                    (cluster.price_bucket / region_width).floor() * region_width,
                )
            })
        },
        |_| false,
        window_ms,
        |fold| fold.finish_regional(region_width),
    )
}

/// Fold every print a closed bar left in one visual price range into a single
/// bubble carrying both sides.
///
/// A closed bar owns one slot, where its prints stack until buy and sell hide each
/// other; the summary draws one mark per bar and price range, with the buy share in
/// [`AggressionCluster::buy_quantity`]. Nothing is dropped.
///
/// Clusters `bar_of` declines to place (the live lane's) pass through untouched.
/// Coverage generation stays in the key, so a summary never spans a recording break.
#[must_use]
pub fn summarize_clusters(
    clusters: Vec<AggressionCluster>,
    bar_of: impl Fn(&AggressionCluster) -> Option<usize>,
) -> Vec<AggressionCluster> {
    // An unbounded window: the bar in the key is the whole admission rule.
    fold_clusters(
        clusters,
        |cluster| {
            bar_of(cluster).map(|bar_index| (bar_index, cluster.generation, cluster.price_bucket))
        },
        |_| false,
        i64::MAX,
        ClusterFold::finish,
    )
}

/// Convert factual grouped transitions into reduction events.
///
/// Each id is keyed on what makes the reduction unique in a sweep (instant,
/// generation, side, visual range), never on its position: a positional id was
/// renumbered whenever the window slid, so the same sealed print changed its
/// evidence ids and the tape's lineage broke on every publication.
#[must_use]
pub fn liquidity_events(transitions: &[LiquidityTransition]) -> Vec<LiquidityEvent> {
    let mut reductions: Vec<&LiquidityTransition> = transitions
        .iter()
        .filter(|transition| {
            transition.before > Decimal::ZERO && transition.after < transition.before
        })
        .collect();
    reductions.sort_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then_with(|| a.generation.cmp(&b.generation))
            .then_with(|| resting_side_key(a.side).cmp(&resting_side_key(b.side)))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
    });
    let mut taken = BTreeSet::new();
    reductions
        .into_iter()
        .map(|transition| {
            let removed = transition.before - transition.after;
            // A collision, astronomically rare, steps to the next free id in
            // the sweep's own order, so it stays deterministic; 0 is never one.
            let mut event_id = reduction_id(transition);
            while event_id == 0 || !taken.insert(event_id) {
                event_id = event_id.wrapping_add(1);
            }
            LiquidityEvent {
                event_id,
                generation: transition.generation,
                side: transition.side,
                price_bucket: transition.price_bucket,
                timestamp_ms: transition.timestamp_ms,
                before: transition.before,
                after: transition.after,
                removed,
                fraction: decimal_fraction(removed, transition.before),
                full_removal: transition.after <= Decimal::ZERO,
                matched_quantity: Decimal::ZERO,
                matched_fraction: 0.0,
                evidence: LiquidityEvidence::DepthOnly,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MatchKey {
    generation: u64,
    passive_side: u8,
    price_bucket: Decimal,
}

/// Conservatively allocate compatible aggressive quantity to reductions.
///
/// Each unit of aggressive quantity and each unit of removed liquidity can be
/// allocated at most once. Compatibility requires the passive side, exact
/// visual range, coverage generation derived by timestamp, and temporal
/// proximity. This is evidence alignment only; it does not label cancellation
/// or execution as a cause.
pub fn correlate_liquidity(
    events: &mut [LiquidityEvent],
    clusters: &mut [AggressionCluster],
    correlation_ms: i64,
) {
    correlate_carried(events, clusters, correlation_ms, &BTreeMap::new(), None);
}

/// [`correlate_liquidity`], continuing a pass that already allocated
/// `carried` of some events (by id) to clusters no longer in `clusters`, and
/// reporting, per event, what it holds of clusters whose first print is
/// before `cut_ms` (carried quantity included).
///
/// Exact when the carried clusters are all older than these and the carried
/// events were processed against them identically: an event walks its
/// candidates nearest first, so what it gives the newer ones is the greedy
/// over them alone with its carried share taken off its budget.
pub(crate) fn correlate_carried(
    events: &mut [LiquidityEvent],
    clusters: &mut [AggressionCluster],
    correlation_ms: i64,
    carried: &BTreeMap<u64, Decimal>,
    cut_ms: Option<i64>,
) -> Vec<Decimal> {
    let correlation_ms = correlation_ms.max(0);
    let mut before_cut = Vec::with_capacity(events.len());
    for event in events.iter_mut() {
        event.matched_quantity = carried
            .get(&event.event_id)
            .copied()
            .unwrap_or(Decimal::ZERO);
        event.matched_fraction = 0.0;
        event.evidence = LiquidityEvidence::DepthOnly;
        before_cut.push(event.matched_quantity);
    }
    for cluster in clusters.iter_mut() {
        cluster.matched_quantity = Decimal::ZERO;
        cluster.liquidity_event_ids.clear();
    }

    let mut compatible: BTreeMap<MatchKey, Vec<usize>> = BTreeMap::new();
    for (index, cluster) in clusters.iter().enumerate() {
        let Some(generation) = cluster.generation else {
            continue;
        };
        compatible
            .entry(MatchKey {
                generation,
                passive_side: resting_side_key(cluster.consumed_side),
                price_bucket: cluster.price_bucket,
            })
            .or_default()
            .push(index);
    }
    let compatible: BTreeMap<MatchKey, Candidates> = compatible
        .into_iter()
        .map(|(key, indices)| (key, Candidates::new(indices, clusters)))
        .collect();

    let mut event_order: Vec<usize> = (0..events.len()).collect();
    event_order.sort_by(|&a, &b| {
        events[a]
            .timestamp_ms
            .cmp(&events[b].timestamp_ms)
            .then_with(|| events[a].event_id.cmp(&events[b].event_id))
    });

    for event_index in event_order {
        let key = MatchKey {
            generation: events[event_index].generation,
            passive_side: resting_side_key(events[event_index].side),
            price_bucket: events[event_index].price_bucket,
        };
        let Some(candidates) = compatible.get(&key) else {
            continue;
        };
        let reach = candidates.reach(events[event_index].timestamp_ms, correlation_ms);
        let mut event_remaining =
            events[event_index].removed - events[event_index].matched_quantity;
        while event_remaining > Decimal::ZERO {
            let best = reach
                .iter()
                .copied()
                .filter(|&cluster_index| {
                    clusters[cluster_index].quantity > clusters[cluster_index].matched_quantity
                        && cluster_distance_ms(
                            events[event_index].timestamp_ms,
                            &clusters[cluster_index],
                        ) <= correlation_ms
                })
                .min_by(|&a, &b| {
                    cluster_distance_ms(events[event_index].timestamp_ms, &clusters[a])
                        .cmp(&cluster_distance_ms(
                            events[event_index].timestamp_ms,
                            &clusters[b],
                        ))
                        .then_with(|| {
                            clusters[a]
                                .first_timestamp_ms
                                .cmp(&clusters[b].first_timestamp_ms)
                        })
                        .then_with(|| clusters[a].agg_id.cmp(&clusters[b].agg_id))
                });
            let Some(cluster_index) = best else {
                break;
            };

            let cluster_remaining =
                clusters[cluster_index].quantity - clusters[cluster_index].matched_quantity;
            let allocation = event_remaining.min(cluster_remaining);
            if allocation <= Decimal::ZERO {
                break;
            }
            events[event_index].matched_quantity += allocation;
            clusters[cluster_index].matched_quantity += allocation;
            event_remaining -= allocation;
            if cut_ms.is_some_and(|cut| clusters[cluster_index].first_timestamp_ms < cut) {
                before_cut[event_index] += allocation;
            }
            if !clusters[cluster_index]
                .liquidity_event_ids
                .contains(&events[event_index].event_id)
            {
                clusters[cluster_index]
                    .liquidity_event_ids
                    .push(events[event_index].event_id);
            }
        }
    }
    // After the walk, so an event whose whole match was carried reads aligned.
    for event in events.iter_mut() {
        event.matched_fraction = decimal_fraction(event.matched_quantity, event.removed);
        if event.matched_quantity > Decimal::ZERO {
            event.evidence = LiquidityEvidence::AggressionAligned;
        }
    }
    before_cut
}

/// The clusters one match key offers, ordered by first print, so an event
/// reads only those its correlation window can reach instead of every print
/// of the key the window has drawn: a wide tape on a full-depth book holds
/// thousands of each, and a scan per reduction made the match quadratic.
struct Candidates {
    /// Cluster indices by `(first_timestamp_ms, index)`; equal starts keep
    /// the caller's order, so a full tie resolves to the same cluster.
    order: Vec<usize>,
    /// `first_timestamp_ms` of each entry of `order`.
    first_ms: Vec<i64>,
    /// The latest `last_timestamp_ms` among `order[..=i]`: nondecreasing,
    /// so the first entry that can still reach back to an event is a bisection.
    latest_last_ms: Vec<i64>,
}

impl Candidates {
    fn new(mut order: Vec<usize>, clusters: &[AggressionCluster]) -> Self {
        order.sort_by_key(|&index| (clusters[index].first_timestamp_ms, index));
        let first_ms = order
            .iter()
            .map(|&index| clusters[index].first_timestamp_ms)
            .collect();
        let latest_last_ms = order
            .iter()
            .scan(i64::MIN, |latest, &index| {
                *latest = (*latest).max(clusters[index].last_timestamp_ms);
                Some(*latest)
            })
            .collect();
        Self {
            order,
            first_ms,
            latest_last_ms,
        }
    }

    /// Every cluster within `correlation_ms` of `timestamp_ms`, in the order
    /// the key collected them by start; a superset is harmless (the caller
    /// filters by distance), a missing one is not, so both bounds saturate.
    fn reach(&self, timestamp_ms: i64, correlation_ms: i64) -> &[usize] {
        let from_ms = timestamp_ms.saturating_sub(correlation_ms);
        let until_ms = timestamp_ms.saturating_add(correlation_ms);
        let low = self.latest_last_ms.partition_point(|&last| last < from_ms);
        let high = self.first_ms.partition_point(|&first| first <= until_ms);
        self.order.get(low..high).unwrap_or(&[])
    }
}

fn cluster_distance_ms(timestamp_ms: i64, cluster: &AggressionCluster) -> i64 {
    if timestamp_ms < cluster.first_timestamp_ms {
        cluster.first_timestamp_ms.saturating_sub(timestamp_ms)
    } else if timestamp_ms > cluster.last_timestamp_ms {
        timestamp_ms.saturating_sub(cluster.last_timestamp_ms)
    } else {
        0
    }
}

fn decimal_fraction(numerator: Decimal, denominator: Decimal) -> f32 {
    if numerator <= Decimal::ZERO || denominator <= Decimal::ZERO {
        return 0.0;
    }
    (numerator / denominator)
        .to_f32()
        .unwrap_or(0.0)
        .clamp(0.0, 1.0)
}

/// FNV-1a over the reduction's identity. The price bucket is normalized, so
/// `1.0` and `1.00` name one range.
fn reduction_id(transition: &LiquidityTransition) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    transition
        .timestamp_ms
        .to_le_bytes()
        .into_iter()
        .chain(transition.generation.to_le_bytes())
        .chain([resting_side_key(transition.side)])
        .chain(transition.price_bucket.normalize().serialize())
        .fold(OFFSET, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(PRIME)
        })
}

pub(crate) fn consumed_side(side: AggressorSide) -> RestingSide {
    match side {
        Side::Buy => BookSide::Ask,
        Side::Sell => BookSide::Bid,
    }
}

fn aggressor_side_key(side: AggressorSide) -> u8 {
    match side {
        Side::Buy => 0,
        Side::Sell => 1,
    }
}

fn resting_side_key(side: RestingSide) -> u8 {
    match side {
        BookSide::Bid => 0,
        BookSide::Ask => 1,
    }
}

#[cfg(test)]
mod tests {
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
        let clusters =
            cluster_aggressions([&later, &earlier], &[coverage(0, None)], grouping(), 100);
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

        let merged = merge_dust_clusters(clusters, dec("10"), 1_000);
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
        let merged = merge_dust_clusters(raw_clusters(&prints), dec("10"), 500);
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
        let merged = merge_dust_clusters(raw_clusters(&prints), dec("10"), 5_000);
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
        let merged = merge_dust_clusters(raw_clusters(&prints), dec("10"), 5_000);
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn a_zero_window_or_threshold_draws_every_print() {
        let prints = [
            aggression(1, 0, "100", "1", Side::Buy, Some(3)),
            aggression(2, 10, "100", "1", Side::Buy, Some(3)),
        ];
        let clusters = raw_clusters(&prints);
        assert_eq!(merge_dust_clusters(clusters.clone(), dec("10"), 0).len(), 2);
        assert_eq!(merge_dust_clusters(clusters, Decimal::ZERO, 5_000).len(), 2);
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

        let merged = merge_dust_clusters(clusters, dec("10"), 5_000);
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
}

#[cfg(test)]
mod correlate_tests;
