//! Closed bars' bubbles and liquidity reductions, settled once per bar.
//!
//! Contract: a bar's marks are what the settled tier's pipeline (cluster,
//! correlate, filter, refine, place) yields for it when run over the bar and
//! [`context_ms`] of history on each side, cut at the live half's seam. They
//! depend on the history and the [`MarkEpoch`], never on the window: a bar
//! at the left edge of the screen correlates with the prints before it as it
//! does in the middle, so a marker never appears, vanishes or changes its
//! evidence on a pan or zoom. Reductions stay unattributed depth
//! observations ([`LiquidityEvidence`](crate::LiquidityEvidence)): aligned
//! with compatible prints or depth only, never a cancel or a fill.
//!
//! A bar is kept in a [`MarkBlock`] once its context is complete and left
//! of the seam; the frame's safety cap, budget fold and paint order are never
//! cached, they read the whole window at assembly. Owner: the settled half's
//! build, through [`HeatBlocks::assemble_marks`].

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;

use super::{HeatAsk, HeatBlocks, sweep};
use crate::HeatmapConfig;
use crate::grouping::EffectiveGrouping;
use crate::interaction::{LiquidityEvent, cluster_aggressions};
use crate::projection::dots::{DotHorizon, VolumeDots};
use crate::projection::heat_cells::PriceRows;
use crate::projection::model::{
    AggressionPrimitive, LiquidityEventPrimitive, PriceWindow, normalized_area_size,
};
use crate::projection::tiers::{
    SizeScale, TierClusters, aggression_primitive, level_centre, refine_tier,
};
use crate::projection::{correlate_tier, event_primitive, shows_reduction};
use crate::timeline::{BarTimeline, SlotSpan};

/// Everything a bar's marks depend on besides the history around it,
/// compared by value: an equal view finds its blocks again.
#[derive(Debug, Clone, PartialEq)]
struct MarkEpoch {
    slots: EffectiveGrouping,
    /// The held price rows' window: where a mark or a reduction is drawn.
    prices: PriceWindow,
    /// The candles' dot level, when the bubbles are volume dots.
    dot_rungs: Option<i64>,
    summarizing: bool,
    /// The settings, but for those only a painter reads, and the tape's
    /// window and width, which no closed bar's mark reads.
    config: HeatmapConfig,
}

/// One sealed bar's marks over `[open, end_ms)`.
#[derive(Debug, PartialEq)]
pub(crate) struct MarkBlock {
    end_ms: i64,
    /// The bubbles drawn in the bar's slot; `x` left for the view.
    marks: Vec<Placed<AggressionPrimitive>>,
    /// Quantity the display floor kept off the bar's slot.
    floored: Decimal,
    /// The reductions inside the bar the display filters keep, correlated
    /// and in time order, before the frame's safety cap.
    events: Vec<Placed<LiquidityEventPrimitive>>,
}

/// A mark placed in its bar's slot: `x` is set at assembly from the slot's
/// index on screen, so the block serves any window.
#[derive(Debug, Clone, PartialEq)]
struct Placed<T> {
    /// Where in the slot, `[0, 1]`; `None` for a volume dot, drawn at the
    /// slot's centre.
    fraction: Option<f64>,
    /// Whether the mark's rows are on the held price rows at all; a
    /// reduction off them still counts toward the safety cap.
    drawn: bool,
    item: T,
}

/// What [`HeatBlocks::assemble_marks`] reads besides the heat's ask.
pub(in crate::projection) struct MarkAsk<'a> {
    pub(in crate::projection) slots: EffectiveGrouping,
    pub(in crate::projection) dots: Option<&'a VolumeDots>,
    pub(in crate::projection) summarizing: bool,
    /// The seam: every print and reduction before it is the settled half's.
    pub(in crate::projection) live_from_ms: i64,
    /// The window's reductions in time order, before correlation
    /// ([`super::SettledHeat::events`]).
    pub(in crate::projection) events: &'a [LiquidityEvent],
    /// Whether reductions are drawn at all: the book is drawn and its
    /// reductions are on.
    pub(in crate::projection) reductions: bool,
}

/// The settled half's bubbles and reductions before the frame's cap, fold
/// and paint order.
#[derive(Debug, Default)]
pub(in crate::projection) struct SettledMarks {
    pub(in crate::projection) aggressions: Vec<AggressionPrimitive>,
    pub(in crate::projection) floored: Decimal,
    /// Each reduction the filters keep, in time order, with whether it is
    /// drawn on the rows.
    pub(in crate::projection) events: Vec<(bool, LiquidityEventPrimitive)>,
}

/// The marks of sealed bars, keyed by bar open, and how far the tape they
/// were cut from had been recorded.
#[derive(Debug, Default)]
pub(super) struct MarkBlocks {
    epoch: Option<MarkEpoch>,
    blocks: BTreeMap<i64, Arc<MarkBlock>>,
    /// The history's print count when the blocks were last checked: a print
    /// recorded since, behind a block's context, drops it.
    recorded: u64,
    /// The [`context_ms`] the blocks were settled with.
    context_ms: i64,
}

impl MarkBlocks {
    /// Forget every block whose context reaches past `from_ms`.
    pub(super) fn drop_from(&mut self, from_ms: i64) {
        let context = self.context_ms;
        self.blocks
            .retain(|_, block| block.end_ms.saturating_add(context) <= from_ms);
    }

    pub(super) fn clear(&mut self) {
        self.blocks.clear();
    }

    #[cfg(test)]
    pub(super) fn block(&self, open_ms: i64) -> Option<&MarkBlock> {
        self.blocks.get(&open_ms).map(Arc::as_ref)
    }
}

/// How much history either side of a bar can decide its marks: a reduction
/// takes from prints a correlation reach away, which other reductions a
/// reach further also took from; a cluster and a dust merge span their own
/// windows. Volume dots fold by bar and never by time.
pub(super) fn context_ms(config: &HeatmapConfig, dots: bool) -> i64 {
    let reach = config.liquidity_correlation_ms.max(0);
    let folds = if dots {
        0
    } else {
        config
            .bubble_cluster_ms
            .max(0)
            .saturating_add(config.bubble_dust_merge_ms.max(0))
    };
    reach.saturating_mul(2).saturating_add(folds)
}

impl HeatBlocks {
    /// The settled half's marks over the window's bars before the seam:
    /// blocks where they exist, a settle elsewhere, and a new block for each
    /// bar that settle covered whose context is complete.
    pub(in crate::projection) fn assemble_marks(
        &mut self,
        heat: &HeatAsk<'_>,
        ask: &MarkAsk<'_>,
    ) -> SettledMarks {
        let history = heat.history;
        let config = history.config();
        let context = context_ms(config, ask.dots.is_some());
        let epoch = Some(MarkEpoch {
            slots: ask.slots,
            prices: heat.prices,
            dot_rungs: ask.dots.map(|dots| dots.candle_level_ticks),
            summarizing: ask.summarizing,
            config: settled_settings(config),
        });
        let marks = &mut self.marks;
        if marks.epoch != epoch {
            marks.blocks.clear();
            marks.epoch = epoch;
        }
        marks.context_ms = context;
        // A print recorded behind a block's context changes it.
        let recorded = history.counters().aggressions_recorded;
        let fresh = recorded
            .checked_sub(marks.recorded)
            .and_then(|fresh| usize::try_from(fresh).ok());
        match fresh {
            Some(fresh) if fresh <= history.aggression_count() => {
                let late = history
                    .aggressions()
                    .skip(history.aggression_count() - fresh)
                    .map(|print| print.timestamp_ms)
                    .min();
                if let Some(late) = late {
                    marks.drop_from(late);
                }
            }
            _ => marks.clear(),
        }
        marks.recorded = recorded;
        let floor = mark_floor(heat);
        if let Some(floor) = floor {
            marks
                .blocks
                .retain(|open, _| open.saturating_sub(context) > floor);
        }

        let Some((first_ms, _)) = heat.timeline.timestamp_range() else {
            return SettledMarks::default();
        };
        let slots: Vec<SlotSpan> = heat
            .timeline
            .slots_between(first_ms, ask.live_from_ms)
            .collect();
        let complete = complete_through_ms(heat, ask.reductions);
        let last_slot = heat.timeline.len().checked_sub(1);
        let storable = |slot: &SlotSpan| {
            let reach_ms = slot.end_ms.saturating_add(context);
            Some(slot.index) != last_slot
                && reach_ms <= ask.live_from_ms
                && complete.is_some_and(|complete| reach_ms < complete)
                && floor.is_none_or(|floor| slot.start_ms.saturating_sub(context) > floor)
        };

        let mut pieces: Vec<(SlotSpan, Arc<MarkBlock>)> = Vec::with_capacity(slots.len());
        let mut unsettled: Vec<SlotSpan> = Vec::new();
        let mut settled_closed = 0_u64;
        for slot in &slots {
            let kept = marks
                .blocks
                .get(&slot.start_ms)
                .filter(|block| block.end_ms == slot.end_ms && storable(slot));
            if let Some(block) = kept {
                pieces.push((*slot, Arc::clone(block)));
                continue;
            }
            unsettled.push(*slot);
        }
        for run in runs(&unsettled) {
            let built = settle(heat, ask, run, floor, context);
            for (slot, block) in run.iter().zip(built) {
                let block = Arc::new(block);
                if Some(slot.index) != last_slot {
                    settled_closed += 1;
                }
                if storable(slot) {
                    marks.blocks.insert(slot.start_ms, Arc::clone(&block));
                    self.stats.mark_blocks_built = self.stats.mark_blocks_built.saturating_add(1);
                }
                pieces.push((*slot, block));
            }
        }
        self.stats.closed_mark_bars = self.stats.closed_mark_bars.saturating_add(settled_closed);
        pieces.sort_by_key(|(slot, _)| slot.index);
        join(heat.timeline, &pieces)
    }
}

/// The settings a closed bar's marks read: all but the painter's and the
/// tape's view (its window and width), which a wheel notch moves.
fn settled_settings(config: &HeatmapConfig) -> HeatmapConfig {
    let mut settings = config.without_painter_only();
    settings.live_lane.window = Default::default();
    settings.live_lane.width_share = Default::default();
    settings
}

/// The instant at or before which the history has lost what a context may
/// read: retention, evicted runs or prints, a cap's restart.
fn mark_floor(heat: &HeatAsk<'_>) -> Option<i64> {
    let history = heat.history;
    [
        history.retention_start_ms(),
        history.runs_evicted_through_ms(),
        history.evicted_through_ms(),
        history
            .book_eviction()
            .map(|eviction| eviction.retained_from_ms),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// The instant before which every print, and with reductions on every book
/// change, has arrived.
fn complete_through_ms(heat: &HeatAsk<'_>, reductions: bool) -> Option<i64> {
    let history = heat.history;
    let book = if reductions {
        Some(history.latest_book_ms()?)
    } else {
        None
    };
    [history.latest_print_ms(), book]
        .into_iter()
        .flatten()
        .min()
}

/// The unbroken runs of consecutive slots in `slots`.
fn runs(slots: &[SlotSpan]) -> impl Iterator<Item = &[SlotSpan]> {
    slots.chunk_by(|a, b| b.index == a.index + 1)
}

/// The marks of `run`'s bars, one block each: the settled tier's pipeline
/// over the run and `context` either side, cut at the seam, each output kept
/// by the bar it is drawn in.
fn settle(
    heat: &HeatAsk<'_>,
    ask: &MarkAsk<'_>,
    run: &[SlotSpan],
    floor: Option<i64>,
    context: i64,
) -> Vec<MarkBlock> {
    let (Some(first), Some(last)) = (run.first(), run.last()) else {
        return Vec::new();
    };
    let history = heat.history;
    let config = history.config();
    let timeline = heat.timeline;
    let from_ms = first.start_ms.saturating_sub(context);
    let to_ms = last.end_ms.saturating_add(context).min(ask.live_from_ms);

    // The native tape keys no candle slot: its prints are the live half's.
    let prints = if ask.dots.is_some_and(|dots| dots.native_tape) {
        Vec::new()
    } else {
        history
            .aggressions_between(from_ms, None)
            .filter(|print| {
                print.timestamp_ms >= from_ms
                    && print.timestamp_ms < to_ms
                    && (ask.dots.is_some() || heat.prices.y(print.price).is_some())
            })
            .collect()
    };
    let cluster_ms = if ask.dots.is_some() {
        0
    } else {
        config.bubble_cluster_ms
    };
    let mut tier = TierClusters {
        tape: Vec::new(),
        slot: cluster_aggressions(prints, heat.coverage, ask.slots, cluster_ms),
        tape_facts: None,
    };
    let mut events = context_events(heat, ask, from_ms, to_ms, floor);
    correlate_tier(&mut events, &mut tier, config, ask.summarizing);
    events.retain(|event| shows_reduction(event, history));
    let (prints_scale, slots_scale) = SizeScale::of(history, ask.dots.is_some());
    let (tier, floored) = refine_tier(
        tier,
        config,
        prints_scale,
        timeline,
        ask.slots,
        ask.summarizing,
        ask.dots.map(|dots| (dots, DotHorizon::of(history))),
    );

    let mut blocks: Vec<MarkBlock> = run
        .iter()
        .map(|slot| MarkBlock {
            end_ms: slot.end_ms,
            marks: Vec::new(),
            floored: Decimal::ZERO,
            events: Vec::new(),
        })
        .collect();
    let block_of = |index: usize| index.checked_sub(first.index).filter(|at| *at < run.len());
    for (time_ms, quantity) in floored {
        if let Some(at) = timeline
            .slot_at(time_ms)
            .filter(|_| time_ms >= first.start_ms && time_ms < ask.live_from_ms)
            .and_then(|slot| block_of(slot.index))
        {
            blocks[at].floored += quantity;
        }
    }
    for cluster in tier.slot {
        let placed = if ask.dots.is_some() {
            timeline
                .slot_at(cluster.first_timestamp_ms)
                .zip(heat.prices.y(level_centre(&cluster)))
                .map(|(slot, y)| (slot, None, y))
        } else {
            timeline
                .slot_at(cluster.timestamp_ms)
                .zip(timeline.locate_in_slot(cluster.timestamp_ms))
                .zip(heat.prices.y(cluster.price))
                .map(|((slot, at), y)| (slot, Some(at.fraction), y))
        };
        let Some((slot, fraction, y)) = placed else {
            continue;
        };
        let Some(at) = block_of(slot.index) else {
            continue;
        };
        let size =
            normalized_area_size(cluster.quantity, slots_scale.at(cluster.first_timestamp_ms));
        blocks[at].marks.push(Placed {
            fraction,
            drawn: true,
            item: aggression_primitive(cluster, 0.0, y, size, false),
        });
    }
    let mut rows = PriceRows::new(ask.slots, heat.prices);
    for event in events {
        let Some(at) = timeline
            .slot_at(event.timestamp_ms)
            .filter(|_| event.timestamp_ms >= first.start_ms)
            .and_then(|slot| block_of(slot.index))
        else {
            continue;
        };
        let fraction = timeline
            .locate(event.timestamp_ms)
            .map_or(0.0, |position| position.fraction);
        let rows = rows.get(event.price_bucket);
        let (y0, y1) = rows.unwrap_or_default();
        blocks[at].events.push(Placed {
            fraction: Some(fraction),
            drawn: rows.is_some(),
            item: event_primitive(event, 0.0, y0, y1),
        });
    }
    blocks
}

/// The reductions a settle over `[from_ms, to_ms)` correlates: the window's
/// own, and those before the window a sweep observes, after `floor`.
fn context_events(
    heat: &HeatAsk<'_>,
    ask: &MarkAsk<'_>,
    from_ms: i64,
    to_ms: i64,
    floor: Option<i64>,
) -> Vec<LiquidityEvent> {
    if !ask.reductions {
        return Vec::new();
    }
    let mut events = Vec::new();
    if from_ms <= heat.start_ms {
        let before = sweep(heat, from_ms, heat.start_ms.saturating_add(1));
        events.extend(before.events.into_iter().filter(|event| {
            event.timestamp_ms >= from_ms
                && event.timestamp_ms <= heat.start_ms
                && floor.is_none_or(|floor| event.timestamp_ms > floor)
        }));
    }
    let low = ask
        .events
        .partition_point(|event| event.timestamp_ms < from_ms);
    let high = ask
        .events
        .partition_point(|event| event.timestamp_ms < to_ms);
    events.extend_from_slice(&ask.events[low..high.max(low)]);
    events
}

/// The pieces' marks placed on `timeline`, in slot order.
fn join(timeline: &BarTimeline, pieces: &[(SlotSpan, Arc<MarkBlock>)]) -> SettledMarks {
    let regions = timeline.region_count() as f64;
    let x = |slot: &SlotSpan, fraction: Option<f64>| match fraction {
        Some(fraction) => (slot.index as f64 + fraction) / regions,
        None => {
            let (left, right) = timeline.slot_bounds(slot.index);
            (left + right) / 2.0
        }
    };
    let mut settled = SettledMarks::default();
    let (marks, events) = pieces.iter().fold((0, 0), |(marks, events), (_, block)| {
        (marks + block.marks.len(), events + block.events.len())
    });
    settled.aggressions.reserve(marks);
    settled.events.reserve(events);
    for (slot, block) in pieces {
        settled.floored += block.floored;
        settled
            .aggressions
            .extend(block.marks.iter().map(|placed| AggressionPrimitive {
                x: x(slot, placed.fraction),
                ..placed.item.clone()
            }));
        settled.events.extend(block.events.iter().map(|placed| {
            (
                placed.drawn,
                LiquidityEventPrimitive {
                    x: x(slot, placed.fraction),
                    ..placed.item.clone()
                },
            )
        }));
    }
    settled
}
