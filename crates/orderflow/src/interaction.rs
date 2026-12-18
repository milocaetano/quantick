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
    cluster_by(aggressions, coverage, grouping, |first_ms, timestamp_ms| {
        cluster_ms > 0 && timestamp_ms.saturating_sub(first_ms) <= cluster_ms
    })
}

/// [`cluster_aggressions`] on a fixed time grid: a cluster holds the prints
/// of one `cluster_ms` cell of exchange time. Where the prints begin never
/// moves a cell, so a sliding window regroups nothing it still shows (#1869).
#[must_use]
pub(crate) fn cluster_aggressions_on_grid<'a>(
    aggressions: impl IntoIterator<Item = &'a Aggression>,
    coverage: &[CoverageSegment],
    grouping: EffectiveGrouping,
    cluster_ms: i64,
) -> Vec<AggressionCluster> {
    let cluster_ms = cluster_ms.max(0);
    cluster_by(aggressions, coverage, grouping, |first_ms, timestamp_ms| {
        cluster_ms > 0 && first_ms.div_euclid(cluster_ms) == timestamp_ms.div_euclid(cluster_ms)
    })
}

/// Cluster same-key prints in time order; a print `joins` the open cluster
/// given its first print's time and its own.
fn cluster_by<'a>(
    aggressions: impl IntoIterator<Item = &'a Aggression>,
    coverage: &[CoverageSegment],
    grouping: EffectiveGrouping,
    joins: impl Fn(i64, i64) -> bool,
) -> Vec<AggressionCluster> {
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
        if let Some(cluster) = current.as_mut()
            && cluster.key == key
            && joins(cluster.first_timestamp_ms, trade.timestamp_ms)
        {
            cluster.push(trade);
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
/// a cluster at or above `dust_quantity_at` its first print (no dust where that is
/// zero) passes through untouched and closes any open merge, so a merged bubble is
/// always contiguous in time. The threshold is read at each cluster's own time, so a
/// later scale never re-merges the past. Quantities, ids and matched evidence are
/// summed and `trade_count` still reports every aggregate trade.
#[must_use]
pub fn merge_dust_clusters(
    clusters: Vec<AggressionCluster>,
    dust_quantity_at: impl Fn(i64) -> Decimal,
    window_ms: i64,
) -> Vec<AggressionCluster> {
    merge_dust_by(clusters, dust_quantity_at, window_ms, |_| 0)
}

/// [`merge_dust_clusters`] on a fixed time grid: a merge only holds clusters
/// whose first print falls in one `window_ms` cell, so where the clusters
/// begin never moves a merge (#1869).
#[must_use]
pub(crate) fn merge_dust_clusters_on_grid(
    clusters: Vec<AggressionCluster>,
    dust_quantity_at: impl Fn(i64) -> Decimal,
    window_ms: i64,
) -> Vec<AggressionCluster> {
    merge_dust_by(clusters, dust_quantity_at, window_ms, |cluster| {
        cluster.first_timestamp_ms.div_euclid(window_ms.max(1))
    })
}

/// The dust merge, with `cell` keeping merges apart.
fn merge_dust_by(
    clusters: Vec<AggressionCluster>,
    dust_quantity_at: impl Fn(i64) -> Decimal,
    window_ms: i64,
    cell: impl Fn(&AggressionCluster) -> i64,
) -> Vec<AggressionCluster> {
    if window_ms <= 0 {
        return clusters;
    }
    fold_clusters(
        clusters,
        |cluster| {
            Some((
                ClusterKey {
                    generation: cluster.generation,
                    side: aggressor_side_key(cluster.side),
                    price_bucket: cluster.price_bucket,
                },
                cell(cluster),
            ))
        },
        |cluster| {
            let dust = dust_quantity_at(cluster.first_timestamp_ms);
            dust <= Decimal::ZERO || cluster.quantity >= dust
        },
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
#[path = "interaction_tests.rs"]
mod interaction_tests;

#[cfg(test)]
mod correlate_tests;
