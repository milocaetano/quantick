//! Bounded facts bridging ingestion to an asynchronous tape publication.
use crate::HeatmapConfig;
use crate::grouping::EffectiveGrouping;
use crate::history::{Aggression, RecordedOpenings};
use crate::interaction::{AggressionCluster, cluster_aggressions, sort_clusters};
use crate::projection::dots::{DotHorizon, fold_dots, native_grouping, window_start};
use crate::projection::tiers::{SizeScale, TierClusters, native_tape_primitives, tier_primitives};
use crate::projection::{
    AggressionPrimitive, DOT_WINDOW_LADDER_MS, HeatmapProjection, PendingInputs, PriceWindow,
    TapeFacts, TapeOverlay, VolumeDots, dot_full_quantity,
};
use crate::timeline::BarTimeline;
use quantick_engine::Trade;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

use crate::projection::model::f64_span;
use crate::projection::pending_overlay::{OverlayCells, OverlayFrame};

/// A view owns this suffix; a frame-bound receipt retires its raw facts.
/// Retained id/time metadata keeps capacity eviction identical after receipt.
#[derive(Default)]
pub struct PendingTape {
    epoch: u64,
    /// Counts on through every epoch, so no receipt of an older one retires a
    /// print of this one.
    next_ordinal: u64,
    /// A print was recorded since the last [`reset`](Self::reset).
    started: bool,
    trades: VecDeque<(u64, Trade)>,
    retained: VecDeque<(u64, i64, i64)>,
    newest_ms: Option<i64>,
    evicted_through_ms: Option<i64>,
    /// The worker's count-cap protection, from its last receipt.
    protected_from_ms: Option<i64>,
    opening_bursts: RecordedOpenings,
    overlay_cells: RefCell<Option<OverlayCells>>,
    /// `trades` as the overlay carries them, until a print arrives or leaves.
    shared_trades: RefCell<Option<Arc<[Trade]>>>,
}

impl PendingTape {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn len(&self) -> usize {
        self.trades.len()
    }
    pub fn is_empty(&self) -> bool {
        self.trades.is_empty()
    }
    pub fn latest_ms(&self) -> Option<i64> {
        self.newest_ms
    }
    pub fn started(&self) -> bool {
        self.started
    }

    /// A new worker/display epoch invalidates receipts, retaining the source's
    /// opening metadata. Source resets additionally call `clear_opening_bursts`.
    pub fn reset(&mut self) -> u64 {
        let epoch = self.epoch.wrapping_add(1);
        let opening_bursts = std::mem::take(&mut self.opening_bursts);
        *self = Self {
            epoch,
            next_ordinal: self.next_ordinal,
            opening_bursts,
            ..Self::default()
        };
        epoch
    }

    /// Another look of the same prints: frames of the old one are refused, and
    /// the prints the worker has not published stay to be drawn.
    pub fn restyle(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1);
        self.overlay_cells.get_mut().take();
        self.epoch
    }

    pub fn record(&mut self, trade: &Trade, config: &HeatmapConfig) -> u64 {
        self.observe_opening_burst(trade.timestamp_ms);
        self.started = true;
        self.next_ordinal = self.next_ordinal.saturating_add(1);
        let ordinal = self.next_ordinal;
        let newest = self
            .newest_ms
            .map_or(trade.timestamp_ms, |time| time.max(trade.timestamp_ms));
        self.newest_ms = Some(newest);
        self.trades.push_back((ordinal, trade.clone()));
        self.shared_trades.get_mut().take();
        self.retained
            .push_back((ordinal, trade.timestamp_ms, newest));
        let cutoff = newest.saturating_sub(config.retention_ms);
        // The worker's count cap stops at its protected prints
        // (`LiquidityHistory::protect_prints_from`); so does this one.
        while self.retained.front().is_some_and(|&(_, time, newest)| {
            newest < cutoff
                || (self.retained.len() > config.max_aggressions
                    && self
                        .protected_from_ms
                        .is_none_or(|protected| time < protected))
        }) {
            let Some((id, time, _)) = self.retained.pop_front() else {
                break;
            };
            self.evicted_through_ms =
                Some(self.evicted_through_ms.map_or(time, |old| old.max(time)));
            self.acknowledge(id);
        }
        ordinal
    }

    /// A small mirror also observes ordinary-mode admissions, so enabling a
    /// tape mid-session cannot mistake the newest visible print for its opening
    /// nor what that tape replaces for older than it was.
    pub fn observe_opening_burst(&mut self, timestamp_ms: i64) {
        self.opening_bursts.observe(timestamp_ms);
        self.newest_ms = self.newest_ms.max(Some(timestamp_ms));
    }

    /// Source/session resets clear facts; display and worker epochs do not.
    pub fn clear_opening_bursts(&mut self) {
        self.opening_bursts = RecordedOpenings::default();
    }

    pub fn opening_bursts(&self, published: Option<&HeatmapProjection>) -> Vec<i64> {
        let mut openings = self.opening_bursts.clone();
        if let Some(facts) = published.and_then(|frame| frame.tape_facts.as_deref()) {
            openings.merge(&facts.opening_bursts);
        }
        openings.windows().to_vec()
    }

    /// Mirror the worker's count-cap protection from a receipt of this epoch:
    /// prints at or after `from_ms` stay past [`HeatmapConfig::max_aggressions`].
    pub fn protect_from(&mut self, from_ms: Option<i64>) {
        self.protected_from_ms = from_ms;
    }

    /// Called only with a receipt belonging to the exact adopted frame/epoch.
    pub fn acknowledge(&mut self, through_id: u64) {
        while self
            .trades
            .front()
            .is_some_and(|(ordinal, _)| *ordinal <= through_id)
        {
            self.trades.pop_front();
            self.shared_trades.get_mut().take();
        }
    }

    /// The pending prints as one shared slice, copied once per change.
    fn shared_trades(&self) -> Arc<[Trade]> {
        Arc::clone(
            self.shared_trades.borrow_mut().get_or_insert_with(|| {
                self.trades.iter().map(|(_, trade)| trade.clone()).collect()
            }),
        )
    }

    pub fn price_range(
        &self,
        published: Option<&HeatmapProjection>,
        now_ms: Option<i64>,
        window_ms: i64,
    ) -> Option<(f64, f64)> {
        let from = now_ms
            .or(self.newest_ms)
            .unwrap_or(i64::MAX)
            .saturating_sub(window_ms);
        let facts = published.and_then(|frame| frame.tape_facts.as_deref());
        let evicted = self.eviction_horizon(facts);
        let recent = |time| {
            let start = window_start(time, DOT_WINDOW_LADDER_MS[0]);
            start >= from && evicted.is_none_or(|horizon| start > horizon)
        };
        let native = facts
            .into_iter()
            .flat_map(|facts| facts.clusters.iter())
            .filter(|cluster| recent(cluster.first_timestamp_ms))
            .map(|cluster| cluster.price);
        let fallback = published
            .filter(|_| facts.is_none())
            .into_iter()
            .flat_map(|frame| &frame.aggressions)
            .filter(|mark| mark.live && recent(mark.first_timestamp_ms))
            .map(|mark| mark.price);
        f64_span(
            native
                .chain(fallback)
                .chain(
                    self.trades
                        .iter()
                        .map(|(_, trade)| trade)
                        .filter(|trade| recent(trade.timestamp_ms))
                        .map(|trade| trade.price),
                )
                .filter_map(|price| price.to_f64()),
        )
    }

    fn eviction_horizon(&self, facts: Option<&TapeFacts>) -> Option<i64> {
        self.evicted_through_ms
            .max(facts.and_then(|facts| facts.evicted_through_ms))
    }

    /// Complete the native tape keys through the UI's accepted suffix using
    /// the same fold and placement functions as the authoritative worker.
    pub fn project(
        &self,
        published: Option<&HeatmapProjection>,
        config: &HeatmapConfig,
        timeline: &BarTimeline,
        prices: PriceWindow,
        dots: &VolumeDots,
    ) -> HeatmapProjection {
        let facts = published.and_then(|frame| frame.tape_facts.as_deref());
        project_suffix(
            self.trades.iter().map(|(_, trade)| trade),
            self.eviction_horizon(facts),
            self.opening_bursts(published),
            published,
            config,
            timeline,
            prices,
            dots,
        )
    }

    /// The suffix as the native cells it touches on a sealed `published`
    /// tape: the same fold [`Self::project`] runs on those keys. `None` where
    /// only the complete projection is exact: no seal, no lane, or a
    /// non-native fold. Depth evidence travels in the folded cells; the
    /// painter carves and rings from the tape frame drawn from them.
    pub(crate) fn overlay(
        &self,
        published: &Arc<HeatmapProjection>,
        config: &HeatmapConfig,
        timeline: &BarTimeline,
        prices: PriceWindow,
        dots: &VolumeDots,
        lanes: Option<(usize, usize)>,
    ) -> Option<TapeOverlay> {
        let facts = published.tape_facts.as_deref()?;
        // The painter draws the overlay over the sealed cells only on their
        // own dot window; a published tape keeps no marks to draw it from.
        if facts
            .seal
            .as_ref()
            .is_none_or(|seal| seal.key.window_ms != dots.tape_window_ms)
        {
            return None;
        }
        let native = native_grouping(config);
        let from = timeline.lane_start_ms()?;
        if !native_cells(facts, dots, native) {
            return None;
        }
        let evicted_through_ms = self.eviction_horizon(Some(facts));
        // Each key is folded again only when a new print touches it.
        let frame = OverlayFrame {
            published,
            facts,
            native,
            dots,
            from_ms: from,
            evicted_through_ms,
        };
        let kept = self.overlay_cells.borrow_mut().take();
        let (cells, kept) = OverlayCells::fold(kept, &frame, &self.trades);
        *self.overlay_cells.borrow_mut() = Some(kept);
        Some(TapeOverlay::new(
            cells,
            from,
            evicted_through_ms,
            self.opening_bursts(Some(published.as_ref())),
            PendingInputs {
                trades: self.shared_trades(),
                published: Arc::clone(published),
                config: config.clone(),
                timeline: timeline.clone(),
                prices,
                dots: dots.clone(),
                lanes,
            },
        ))
    }
}

/// Whether `facts` are one native fold, so a suffix refolds only the keys it
/// touches; a grouping transition fails the width check.
fn native_cells(facts: &TapeFacts, dots: &VolumeDots, native: EffectiveGrouping) -> bool {
    dots.native_tape
        && dots.tape_window_ms == DOT_WINDOW_LADDER_MS[0]
        && dots.tape_level_ticks == 1
        && facts
            .clusters
            .iter()
            .all(|cluster| cluster.price_span == native.bucket_width)
}

/// The suffix's prints on the tape from `from`, as unattributed aggressions.
fn suffix_prints<'t>(
    trades: impl Iterator<Item = &'t Trade>,
    from: i64,
    dots: &VolumeDots,
) -> Vec<Aggression> {
    trades
        .filter(|trade| window_start(trade.timestamp_ms, dots.tape_window_ms) >= from)
        .map(|trade| Aggression {
            agg_id: trade.agg_id,
            timestamp_ms: trade.timestamp_ms,
            price: trade.price,
            quantity: trade.quantity,
            side: trade.side,
            generation: None,
        })
        .collect()
}

fn touched_keys(
    clusters: &[AggressionCluster],
    dots: &VolumeDots,
    native: EffectiveGrouping,
) -> BTreeSet<(i64, Decimal)> {
    clusters
        .iter()
        .map(|cluster| {
            (
                window_start(cluster.timestamp_ms, dots.tape_window_ms),
                (cluster.price / native.bucket_width).floor() * native.bucket_width,
            )
        })
        .collect()
}

/// [`PendingTape::project`] over any suffix: `evicted_through_ms` and
/// `opening_bursts` already span the suffix and the published frame.
#[allow(clippy::too_many_arguments)]
pub(in crate::projection) fn project_suffix<'t>(
    trades: impl Iterator<Item = &'t Trade>,
    evicted_through_ms: Option<i64>,
    opening_bursts: Vec<i64>,
    published: Option<&HeatmapProjection>,
    config: &HeatmapConfig,
    timeline: &BarTimeline,
    prices: PriceWindow,
    dots: &VolumeDots,
) -> HeatmapProjection {
    let native = native_grouping(config);
    let from = timeline.lane_start_ms().unwrap_or(i64::MIN);
    let raw = suffix_prints(trades, from, dots);
    let facts = published.and_then(|frame| frame.tape_facts.as_deref());
    // The worker owns validated book coverage. Pending tape geometry does
    // not wait for it and never guesses the generation of a queued print.
    let mut clusters = cluster_aggressions(&raw, &[], native, 0);
    let mut unchanged = Vec::new();
    if let Some(facts) = facts {
        // A published native cell is already a canonical fold; only keys
        // touched by this suffix are folded again.
        if native_cells(facts, dots, native) {
            let touched = touched_keys(&clusters, dots, native);
            for cluster in facts.clusters.iter() {
                let start = window_start(cluster.first_timestamp_ms, dots.tape_window_ms);
                if start < from || evicted_through_ms.is_some_and(|horizon| start <= horizon) {
                    continue;
                }
                if touched.contains(&(start, cluster.price_bucket)) {
                    clusters.push(cluster.clone());
                } else {
                    unchanged.push(cluster.clone());
                }
            }
        } else {
            clusters.extend(facts.clusters.iter().cloned());
        }
    } else if let Some(frame) = published {
        clusters.extend(
            frame
                .aggressions
                .iter()
                .filter(|mark| mark.live)
                .map(as_cluster),
        );
    }
    clusters
        .retain(|cluster| window_start(cluster.first_timestamp_ms, dots.tape_window_ms) >= from);
    let mut folded = fold_dots(
        clusters,
        true,
        dots,
        native,
        DotHorizon {
            recorded_from_ms: None,
            evicted_through_ms,
        },
    );
    if !unchanged.is_empty() {
        folded.extend(unchanged);
        sort_clusters(&mut folded);
    }
    let floor = config.bubbles.display_floor();
    let floored_quantity = floor.floored(folded.iter().map(|cluster| cluster.quantity));
    let tape_facts = Arc::new(TapeFacts {
        clusters: folded.into(),
        evicted_through_ms,
        floored_quantity,
        opening_bursts,
        floor,
        seal: None,
        carry: None,
    });
    let reference = dot_full_quantity(config);
    let mut projection = published
        .map(without_live_aggressions)
        .unwrap_or_else(|| HeatmapProjection::empty(config.enabled, native));
    projection.floored_quantity +=
        floored_quantity - facts.map_or(Decimal::ZERO, |facts| facts.floored_quantity);
    let visible = tape_facts
        .clusters
        .iter()
        .filter(|cluster| floor.shows(cluster.quantity))
        .cloned();
    let primitives = if dots.native_tape {
        native_tape_primitives(visible, timeline, prices, SizeScale::Fixed(reference), dots)
    } else {
        tier_primitives(
            TierClusters {
                tape: visible.collect(),
                slot: Vec::new(),
                tape_facts: None,
            },
            timeline,
            prices,
            (SizeScale::Fixed(reference), SizeScale::Fixed(reference)),
            Some(dots),
        )
    };
    projection.tape_facts = Some(tape_facts);
    if projection.aggressions.is_empty() {
        projection.aggressions = primitives;
    } else {
        projection.aggressions.extend(primitives);
    }
    projection
        .aggressions
        .sort_by_cached_key(|mark| mark.quantity);
    projection.volume_dots = true;
    projection.live_now_x = timeline
        .live_now_position()
        .map(|position| position.normalized);
    projection
}

/// The live primitives are about to be replaced, so their id vectors are not
/// copied.
fn without_live_aggressions(frame: &HeatmapProjection) -> HeatmapProjection {
    HeatmapProjection {
        heat_profile: frame.heat_profile,
        enabled: frame.enabled,
        floored_quantity: frame.floored_quantity,
        summarized: frame.summarized,
        cells: Arc::clone(&frame.cells),
        tiles: Arc::clone(&frame.tiles),
        current_book: frame.current_book,
        aggressions: frame
            .aggressions
            .iter()
            .filter(|mark| !mark.live)
            .cloned()
            .collect(),
        tape_facts: frame.tape_facts.clone(),
        volume_dots: frame.volume_dots,
        liquidity_events: frame.liquidity_events.clone(),
        gaps: Arc::clone(&frame.gaps),
        bbo_lines: Arc::clone(&frame.bbo_lines),
        live_now_x: frame.live_now_x,
        lane_ms: frame.lane_ms,
        forming_ms: frame.forming_ms,
        price_window: frame.price_window,
        effective_grouping: frame.effective_grouping,
        aggression_reference: frame.aggression_reference,
        summary_reference: frame.summary_reference,
        heat_column_ms: frame.heat_column_ms,
        dropped_cells: frame.dropped_cells,
        folded_aggressions: frame.folded_aggressions,
        dropped_liquidity_events: frame.dropped_liquidity_events,
        unbuilt_live_marks: None,
    }
}

fn as_cluster(mark: &AggressionPrimitive) -> AggressionCluster {
    AggressionCluster {
        agg_id: mark.agg_id,
        agg_ids: mark.agg_ids.clone(),
        generation: mark.generation,
        side: mark.side,
        consumed_side: mark.consumed_side,
        price_bucket: mark.price_bucket,
        price_span: mark.price_span,
        quantity: mark.quantity,
        buy_quantity: mark.buy_quantity,
        price: mark.price,
        timestamp_ms: mark.first_timestamp_ms,
        timestamp_quantity: mark.timestamp_quantity,
        first_timestamp_ms: mark.first_timestamp_ms,
        last_timestamp_ms: mark.last_timestamp_ms,
        trade_count: mark.trade_count,
        matched_quantity: mark.matched_quantity,
        liquidity_event_ids: mark.liquidity_event_ids.clone(),
    }
}
