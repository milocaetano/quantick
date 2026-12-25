//! Closed bars' bubbles and liquidity reductions, settled once per bar.
//!
//! Contract: the settled tier's pipeline (cluster, correlate, filter,
//! refine, place) runs over the window's bars before the seam and
//! [`context_ms`] of history before them, cut at the live half's seam, so a
//! bar at the left edge of the screen correlates with the prints before it
//! as it does in the middle. Reductions stay unattributed depth observations
//! ([`LiquidityEvidence`](crate::LiquidityEvidence)): aligned with
//! compatible prints or depth only, never a cancel or a fill.
//!
//! A bar is kept in a [`MarkBlock`] only where its marks are exactly its
//! own: on a native tape the settled half keys no print, so each reduction
//! is filtered alone, at its own time; volume dots with no reduction to
//! match fold by bar. Clusters and dust merges chain from the first print a
//! run reads, and correlation is greedy in time, so elsewhere a bar settled
//! by another run could differ: the window is settled whole and kept whole
//! ([`KeptWindow`]) until something it read changes ([`WindowInputs`]). The
//! budget fold reads the whole window and is kept with it; the frame's
//! safety cap and paint order are applied at assembly. Owner: the settled
//! half's build, through [`HeatBlocks::assemble_marks`].

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;

use super::{BarKey, ColourKey, HeatAsk, HeatBlock, HeatBlocks, drop_foreign, sweep};
use crate::HeatmapConfig;
use crate::grouping::EffectiveGrouping;
use crate::history::CoverageSegment;
use crate::interaction::{LiquidityEvent, cluster_aggressions};
use crate::projection::dots::{DotHorizon, VolumeDots};
use crate::projection::fold::{FoldOrder, fold_to_budget};
use crate::projection::heat_cells::PriceRows;
use crate::projection::model::{
    AggressionPrimitive, LiquidityEventPrimitive, PriceWindow, normalized_area_size,
};
use crate::projection::tiers::{
    SizeScale, TierClusters, aggression_primitive, level_centre, refine_tier,
};
use crate::projection::{ReductionFloor, correlate_tier, event_primitive};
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
    /// The history's epoch and the settings a closed bar's marks read
    /// ([`super::settled_settings`]), and the scales a reduction's size is
    /// judged on.
    epoch: ColourKey,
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

impl MarkBlock {
    fn empty(end_ms: i64) -> Self {
        Self {
            end_ms,
            marks: Vec::new(),
            floored: Decimal::ZERO,
            events: Vec::new(),
        }
    }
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

/// The reductions a settle reads: the window's not yet taken, and the heat
/// blocks kept before the window.
struct WindowEvents<'a> {
    events: Vec<LiquidityEvent>,
    taken: usize,
    kept: &'a BTreeMap<BarKey, Arc<HeatBlock>>,
}

impl WindowEvents<'_> {
    /// The reductions in `[from_ms, to_ms)`, past those already taken: runs
    /// come in time order and share no reduction (several runs in one
    /// window settle only bar-local marks, with no context after a run), so
    /// each is taken once, and a run over every one moves them all.
    fn take(&mut self, from_ms: i64, to_ms: i64) -> Vec<LiquidityEvent> {
        let rest = &self.events[self.taken..];
        let from = self.taken + rest.partition_point(|event| event.timestamp_ms < from_ms);
        let to = from + self.events[from..].partition_point(|event| event.timestamp_ms < to_ms);
        if from == 0 && to == self.events.len() {
            self.taken = 0;
            return std::mem::take(&mut self.events);
        }
        self.taken = to;
        self.events[from..to].to_vec()
    }

    /// The reductions the kept heat blocks observed in `[from_ms, to_ms]`,
    /// in time order; `None` unless one unbroken run of blocks covers it.
    fn kept_between(&self, from_ms: i64, to_ms: i64) -> Option<Vec<LiquidityEvent>> {
        let mut covering = Vec::new();
        let mut next_open: Option<i64> = None;
        // An open none of whose blocks joins the run yet.
        let mut unjoined: Option<i64> = None;
        for ((open, _), block) in self.kept.range(..=(to_ms, i64::MAX)).rev() {
            // Bars sharing an open: one joining block spans the others.
            if next_open == Some(*open) {
                continue;
            }
            if unjoined.is_some_and(|unjoined| unjoined != *open) {
                return None;
            }
            let joins = match next_open {
                None => block.end_ms > to_ms,
                Some(next) => block.end_ms == next,
            };
            if !joins {
                unjoined = Some(*open);
                continue;
            }
            unjoined = None;
            covering.push(block);
            next_open = Some(*open);
            if *open <= from_ms {
                break;
            }
        }
        next_open.filter(|open| *open <= from_ms)?;
        let inside =
            |event: &&LiquidityEvent| event.timestamp_ms >= from_ms && event.timestamp_ms <= to_ms;
        Some(
            covering
                .iter()
                .rev()
                .flat_map(|block| block.events.iter().filter(inside).cloned())
                .collect(),
        )
    }
}

/// What [`HeatBlocks::assemble_marks`] reads besides the heat's ask.
pub(in crate::projection) struct MarkAsk<'a> {
    pub(in crate::projection) slots: EffectiveGrouping,
    pub(in crate::projection) dots: Option<&'a VolumeDots>,
    pub(in crate::projection) summarizing: bool,
    /// The seam: every print and reduction before it is the settled half's.
    pub(in crate::projection) live_from_ms: i64,
    /// Whether reductions are drawn at all: the book is drawn and its
    /// reductions are on.
    pub(in crate::projection) reductions: bool,
    /// The most bubbles the window draws; the rest fold into a neighbour.
    pub(in crate::projection) budget: Option<usize>,
}

/// The settled half's bubbles, folded to the budget, and reductions, before
/// the frame's cap and paint order.
#[derive(Debug, Clone, Default)]
pub(in crate::projection) struct SettledMarks {
    pub(in crate::projection) aggressions: Vec<AggressionPrimitive>,
    pub(in crate::projection) floored: Decimal,
    /// Bubbles folded into a neighbour to fit [`MarkAsk::budget`].
    pub(in crate::projection) folded: usize,
    /// Each reduction the filters keep, in time order.
    pub(in crate::projection) events: Vec<LiquidityEventPrimitive>,
    /// The ids of those off the held price rows: they count toward the
    /// safety cap, but are not drawn.
    pub(in crate::projection) off_rows: Vec<u64>,
    /// Prints read to settle them.
    walked: u64,
}

/// What a whole-window settle reads besides the [`MarkEpoch`] and the prints
/// before the seam, compared by value.
#[derive(Debug, PartialEq)]
struct WindowInputs {
    slots: Vec<SlotSpan>,
    /// The regions the x axis is divided into.
    regions: usize,
    live_from_ms: i64,
    budget: Option<usize>,
    /// Where the heat's window starts: reductions before it are the context's.
    heat_start_ms: i64,
    /// The losses ([`mark_floor`]) and evicted prints that reach what the
    /// settle reads; an earlier one changes nothing.
    floor: Option<i64>,
    evicted_through_ms: Option<i64>,
    recorded_from_ms: Option<i64>,
    /// The `(prints, slots)` size references where the settle begins: until a
    /// scale logs its first, every instant reads the live one, which a print
    /// after the seam moves.
    references: (Decimal, Decimal),
    /// How far the book reaches into the context before the heat's window.
    context_book_ms: Option<i64>,
    coverage: Vec<CoverageSegment>,
    /// The window's reductions, before correlation.
    events: Vec<LiquidityEvent>,
}

/// A window whose bars are not independent, settled whole.
#[derive(Debug)]
struct KeptWindow {
    inputs: WindowInputs,
    settled: SettledMarks,
}

/// The marks of sealed bars, keyed by bar span, and how far the tape they
/// were cut from had been recorded.
#[derive(Debug, Default)]
pub(super) struct MarkBlocks {
    epoch: Option<MarkEpoch>,
    blocks: BTreeMap<BarKey, Arc<MarkBlock>>,
    window: Option<KeptWindow>,
    /// The history's print count when the blocks were last checked: a print
    /// recorded since, behind a block's context, drops it.
    recorded: u64,
    /// The [`context_ms`] the blocks were settled with.
    context_ms: i64,
}

impl MarkBlocks {
    /// Forget every block whose context reaches past `from_ms`, and the
    /// window when `from_ms` is before its seam.
    fn drop_from(&mut self, from_ms: i64) {
        let context = self.context_ms;
        self.blocks
            .retain(|_, block| block.end_ms.saturating_add(context) <= from_ms);
        self.window
            .take_if(|window| window.inputs.live_from_ms > from_ms);
    }

    fn clear(&mut self) {
        self.blocks.clear();
        self.window = None;
    }

    /// The first kept block of a bar that opens at `open_ms`.
    #[cfg(test)]
    pub(super) fn block(&self, open_ms: i64) -> Option<&MarkBlock> {
        (self.blocks.range((open_ms, i64::MIN)..=(open_ms, i64::MAX)))
            .next()
            .map(|(_, block)| block.as_ref())
    }
}

/// How much history before the window a settle reads, so the left edge is
/// settled as the middle is: a reduction takes from prints a correlation
/// reach away, which other reductions a reach further also took from; a
/// cluster and a dust merge span their own windows. Volume dots fold by bar
/// and never by time. A bound in practice, not a proof: the greedy chains
/// can reach further.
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
    ///
    /// `events` are the window's reductions before the seam, in time order
    /// and before correlation ([`super::SettledHeat::events`]); each run of
    /// bars takes its own, so none is copied.
    pub(in crate::projection) fn assemble_marks(
        &mut self,
        heat: &HeatAsk<'_>,
        ask: &MarkAsk<'_>,
        events: Vec<LiquidityEvent>,
    ) -> SettledMarks {
        let mut events = WindowEvents {
            events,
            taken: 0,
            kept: &self.blocks,
        };
        let history = heat.history;
        let config = history.config();
        // A bar's settle is independent of the run that covers it where no
        // print is clustered on the candles, or where dots, folded by bar,
        // have no reduction to match.
        let local = (ask.dots).is_some_and(|dots| dots.native_tape || !ask.reductions);
        let context = if local {
            0
        } else {
            context_ms(config, ask.dots.is_some())
        };
        let epoch = Some(MarkEpoch {
            slots: ask.slots,
            prices: heat.prices,
            dot_rungs: ask.dots.map(|dots| dots.candle_level_ticks),
            summarizing: ask.summarizing,
            epoch: ColourKey::of(history, heat.epoch),
        });
        let marks = &mut self.marks;
        if marks.epoch != epoch {
            marks.clear();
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
        let floor = mark_floor(heat, ask.reductions);
        if let Some(floor) = floor {
            marks
                .blocks
                .retain(|(open, _), _| open.saturating_sub(context) > floor);
        }

        let Some((first_ms, _)) = heat.timeline.timestamp_range() else {
            return SettledMarks::default();
        };
        let slots: Vec<SlotSpan> = heat
            .timeline
            .slots_between(first_ms, ask.live_from_ms)
            .collect();
        drop_foreign(&mut marks.blocks, &slots);
        let inputs = (!local).then(|| {
            let from_ms = first_ms.saturating_sub(context);
            let reached = |lost: &i64| *lost >= from_ms;
            let (prints, bars) = SizeScale::of(history, ask.dots.is_some());
            WindowInputs {
                slots: slots.clone(),
                regions: heat.timeline.region_count(),
                live_from_ms: ask.live_from_ms,
                budget: ask.budget,
                heat_start_ms: heat.start_ms,
                floor: floor.filter(reached),
                evicted_through_ms: history.evicted_through_ms().filter(reached),
                recorded_from_ms: history.recorded_from_ms(),
                references: (prints.at(from_ms), bars.at(from_ms)),
                context_book_ms: (history.latest_book_ms()).map(|ms| ms.min(heat.start_ms)),
                coverage: heat.coverage.to_vec(),
                events: events.events.clone(),
            }
        });
        if let Some(window) = &marks.window
            && inputs.as_ref() == Some(&window.inputs)
        {
            return window.settled.clone();
        }
        let complete = complete_through_ms(heat, ask.reductions);
        let last_slot = heat.timeline.len().checked_sub(1);
        let storable = |slot: &SlotSpan| {
            let reach_ms = slot.end_ms.saturating_add(context);
            local
                && Some(slot.index) != last_slot
                && reach_ms <= ask.live_from_ms
                && complete.is_some_and(|complete| reach_ms < complete)
                && floor.is_none_or(|floor| slot.start_ms.saturating_sub(context) > floor)
        };

        // Bars that settle nothing: one whose successor shares its open, which
        // `slot_at` gives every mark, and dots of a bar that lost prints
        // ([`DotHorizon`]).
        let first_index = slots.first().map_or(0, |slot| slot.index);
        let evicted = (history.evicted_through_ms())
            .filter(|_| ask.dots.is_some_and(|dots| !dots.native_tape));
        let empty = |slot: &SlotSpan| {
            local
                && (evicted.is_some_and(|evicted| slot.start_ms <= evicted)
                    || (slots.get(slot.index - first_index + 1))
                        .is_some_and(|next| next.start_ms == slot.start_ms))
        };

        // In slot order, so the reductions come out in time order: a kept
        // bar from its block, every other unbroken run of bars settled.
        let mut settled = SettledMarks::default();
        let mut unsettled: Vec<SlotSpan> = Vec::new();
        let mut settled_closed = 0_u64;
        for slot in slots.iter().map(Some).chain([None]) {
            let kept = slot.and_then(|slot| {
                if empty(slot) {
                    return Some(Arc::new(MarkBlock::empty(slot.end_ms)));
                }
                marks
                    .blocks
                    .get(&(slot.start_ms, slot.end_ms))
                    .filter(|_| storable(slot))
                    .cloned()
            });
            if slot.is_some() && kept.is_none() {
                unsettled.extend(slot);
                continue;
            }
            if !unsettled.is_empty() {
                settled_closed += unsettled
                    .iter()
                    .filter(|slot| Some(slot.index) != last_slot)
                    .count() as u64;
                let built = settle(
                    heat,
                    ask,
                    &unsettled,
                    (floor, context),
                    &storable,
                    (&mut events, &mut settled),
                );
                for (span, block) in built {
                    marks.blocks.insert(span, Arc::new(block));
                    self.stats.mark_blocks_built = self.stats.mark_blocks_built.saturating_add(1);
                }
                unsettled.clear();
            }
            if let (Some(slot), Some(block)) = (slot, kept) {
                place_block(heat.timeline, slot, &block, &mut settled);
            }
        }
        self.stats.closed_mark_bars = self.stats.closed_mark_bars.saturating_add(settled_closed);
        self.stats.settled_prints_walked = self
            .stats
            .settled_prints_walked
            .saturating_add(settled.walked);
        if let Some(budget) = ask.budget {
            let unfolded = settled.aggressions.len();
            fold_to_budget(
                &mut settled.aggressions,
                budget,
                FoldOrder::SmallestFirst,
                // The scale the marks were drawn on: summary pies folded against the
                // print scale would all peg at the largest radius.
                SizeScale::of(history, false).1,
                Some(heat.timeline),
            );
            settled.folded = unfolded.saturating_sub(settled.aggressions.len());
        }
        marks.window = inputs.map(|inputs| KeptWindow {
            inputs,
            settled: settled.clone(),
        });
        settled
    }
}

/// The instant at or before which the history has lost what a context may
/// read: evicted prints and, where marks read the book, retention, evicted
/// runs, a cap's restart.
fn mark_floor(heat: &HeatAsk<'_>, reductions: bool) -> Option<i64> {
    let history = heat.history;
    if !reductions && heat.coverage.is_empty() {
        return history.evicted_through_ms();
    }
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

/// Settle `run`'s bars, unbroken and in order: the settled tier's pipeline
/// over the run and `context` before and after it, cut at the seam, each
/// output drawn in the bar it falls in. Every output is placed into
/// `settled`, in time order for the reductions; the bars `keep` accepts are
/// also returned as blocks, by bar span.
fn settle(
    heat: &HeatAsk<'_>,
    ask: &MarkAsk<'_>,
    run: &[SlotSpan],
    (floor, context): (Option<i64>, i64),
    keep: &dyn Fn(&SlotSpan) -> bool,
    (window_events, settled): (&mut WindowEvents<'_>, &mut SettledMarks),
) -> Vec<(BarKey, MarkBlock)> {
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
            .inspect(|_| settled.walked += 1)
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
    let mut events = context_events(heat, ask, (from_ms, to_ms), floor, window_events);
    correlate_tier(&mut events, &mut tier, config, ask.summarizing);
    let mut floor = ReductionFloor::new(history);
    events.retain(|event| floor.shows(event));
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

    let mut blocks: Vec<Option<MarkBlock>> = run
        .iter()
        .map(|slot| keep(slot).then(|| MarkBlock::empty(slot.end_ms)))
        .collect();
    let block_of = |index: usize| index.checked_sub(first.index).filter(|at| *at < run.len());
    for (time_ms, quantity) in floored {
        if let Some(at) = timeline
            .slot_at(time_ms)
            .filter(|_| time_ms >= first.start_ms && time_ms < ask.live_from_ms)
            .and_then(|slot| block_of(slot.index))
        {
            settled.floored += quantity;
            if let Some(block) = &mut blocks[at] {
                block.floored += quantity;
            }
        }
    }
    settled.aggressions.reserve(tier.slot.len());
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
        let mark = aggression_primitive(cluster, x_of(timeline, &slot, fraction), y, size, false);
        if let Some(block) = &mut blocks[at] {
            block.marks.push(Placed {
                fraction,
                drawn: true,
                item: mark.clone(),
            });
        }
        settled.aggressions.push(mark);
    }
    let mut rows = PriceRows::new(ask.slots, heat.prices);
    settled.events.reserve(events.len());
    for event in events {
        let Some((slot, at)) = timeline
            .slot_at(event.timestamp_ms)
            .filter(|_| event.timestamp_ms >= first.start_ms)
            .and_then(|slot| Some((slot, block_of(slot.index)?)))
        else {
            continue;
        };
        let fraction = timeline
            .locate(event.timestamp_ms)
            .map(|position| position.fraction);
        let rows = rows.get(event.price_bucket);
        let (y0, y1) = rows.unwrap_or_default();
        let x = x_of(timeline, &slot, Some(fraction.unwrap_or_default()));
        let primitive = event_primitive(event, x, y0, y1);
        if let Some(block) = &mut blocks[at] {
            block.events.push(Placed {
                fraction: Some(fraction.unwrap_or_default()),
                drawn: rows.is_some(),
                item: primitive.clone(),
            });
        }
        if rows.is_none() {
            settled.off_rows.push(primitive.event_id);
        }
        settled.events.push(primitive);
    }
    run.iter()
        .zip(blocks)
        .filter_map(|(slot, block)| Some(((slot.start_ms, slot.end_ms), block?)))
        .collect()
}

/// The reductions a settle over `[from_ms, to_ms)` correlates: the window's
/// own, and those at or before the window's start that a sweep observes
/// after `floor`, so a bar settled at the left edge equals one settled
/// inside.
fn context_events(
    heat: &HeatAsk<'_>,
    ask: &MarkAsk<'_>,
    (from_ms, to_ms): (i64, i64),
    floor: Option<i64>,
    window: &mut WindowEvents<'_>,
) -> Vec<LiquidityEvent> {
    if !ask.reductions {
        return Vec::new();
    }
    let mut events = window.take(from_ms, to_ms);
    if from_ms <= heat.start_ms {
        // The heat blocks already hold what a sweep would observe there.
        let mut before = window
            .kept_between(from_ms, heat.start_ms)
            .unwrap_or_else(|| {
                sweep(heat, heat.prices, from_ms, heat.start_ms.saturating_add(1))
                    .events
                    .into_iter()
                    .filter(|event| {
                        event.timestamp_ms >= from_ms && event.timestamp_ms <= heat.start_ms
                    })
                    .collect()
            });
        before.retain(|event| floor.is_none_or(|floor| event.timestamp_ms > floor));
        before.append(&mut events);
        events = before;
    }
    events
}

/// Where a mark `fraction` of the way into `slot` is drawn; a volume dot
/// (`None`) is drawn at the slot's centre.
fn x_of(timeline: &BarTimeline, slot: &SlotSpan, fraction: Option<f64>) -> f64 {
    match fraction {
        Some(fraction) => (slot.index as f64 + fraction) / timeline.region_count() as f64,
        None => {
            let (left, right) = timeline.slot_bounds(slot.index);
            (left + right) / 2.0
        }
    }
}

/// A kept bar's marks, placed in `slot` on `timeline`.
fn place_block(
    timeline: &BarTimeline,
    slot: &SlotSpan,
    block: &MarkBlock,
    settled: &mut SettledMarks,
) {
    settled.floored += block.floored;
    settled
        .aggressions
        .extend(block.marks.iter().map(|placed| AggressionPrimitive {
            x: x_of(timeline, slot, placed.fraction),
            ..placed.item.clone()
        }));
    for placed in &block.events {
        if !placed.drawn {
            settled.off_rows.push(placed.item.event_id);
        }
        settled.events.push(LiquidityEventPrimitive {
            x: x_of(timeline, slot, placed.fraction),
            ..placed.item.clone()
        });
    }
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
