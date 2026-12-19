//! Closed bars' settled heat, swept once into blocks and reused.
//!
//! Contract: [`HeatBlocks::assemble`] returns the drafts, run quantities and
//! reductions one sweep of the whole window returns. A bar sealed by the
//! tape's own rule ([`super::seal_from_ms`], never before the book passed
//! it) is swept once into a [`HeatBlock`] keyed by its open under a
//! [`BlockEpoch`] compared by value; every later build sweeps only what no
//! block holds (the open zone, a bar the window clips, a bar never sealed
//! here) and stitches the pieces. Colour, the cell cap and the coverage gaps
//! are never cached: the settled build reads them at assembly. A reduction
//! id collision (a 64-bit hash) is stepped within one stretch only, where
//! one sweep stepped it across the window. On a native tape each bar's
//! reductions are kept beside its heat ([`marks`]). Owner: the
//! settled half's build ([`super::project_settled_grouped`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use rust_decimal::Decimal;

use super::constants;
use super::heat_cells::{DraftCell, PriceRows};
use super::model::PriceWindow;
use super::tape_reuse::seal_from_ms;
use crate::grouping::{EffectiveGrouping, GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::history::{CoverageSegment, LiquidityHistory, RestingSide};
use crate::interaction::{LiquidityEvent, liquidity_events};
use crate::timeline::{BarTimeline, SlotSpan};

mod marks;
pub(super) use marks::{MarkAsk, SettledMarks};

/// Everything a block's content depends on besides its bar's span, compared
/// by value: no revision counter, so an equal view finds its blocks again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockEpoch {
    grouping: EffectiveGrouping,
    /// The held price rows' window: where each band's rows fall.
    prices: PriceWindow,
    /// A tape on screen: each bar draws summary bands, not its runs.
    lane_form: bool,
    events: bool,
}

/// One sealed bar's settled heat over `[open, end_ms)`.
#[derive(Debug, PartialEq)]
pub(crate) struct HeatBlock {
    end_ms: i64,
    /// The bar's summary bands, lane form only, `x` left for the slot the
    /// bar is drawn in.
    summary: Vec<DraftCell>,
    /// The runs inside the bar, cut at its edges; without a tape only.
    pieces: Vec<Piece>,
    /// The quantities of the runs that begin inside the bar, and of those
    /// carried into it from before its open.
    starts: Vec<Decimal>,
    carried_in: Vec<Decimal>,
    /// The reductions observed inside the bar, before correlation.
    events: Vec<LiquidityEvent>,
}

/// A run cut to the stretch one sweep or block covers; `continues` when the
/// run began before that stretch.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    run: VisualLiquidityRun,
    continues: bool,
}

/// What [`HeatBlocks::assemble`] reads: the settled build's window and
/// inputs.
pub(super) struct HeatAsk<'a> {
    pub(super) history: &'a LiquidityHistory,
    pub(super) timeline: &'a BarTimeline,
    pub(super) prices: PriceWindow,
    pub(super) grouping: EffectiveGrouping,
    pub(super) coverage: &'a [CoverageSegment],
    /// Whether reductions are wanted at all.
    pub(super) events: bool,
    /// `[start_ms, end_ms)`: the window one sweep would cover.
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) open_run_end_ms: i64,
}

/// The settled half's heat before colour and cap.
#[derive(Debug, Default)]
pub(super) struct SettledHeat {
    pub(super) drafts: Vec<DraftCell>,
    /// One entry per drawn run, for the visible reference.
    pub(super) run_quantities: Vec<Decimal>,
    /// Reductions in time order, before correlation.
    pub(super) events: Vec<LiquidityEvent>,
}

/// Cumulative counts of the work [`HeatBlocks`] did, for diagnosis and tests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeatBlockStats {
    /// Closed bars a build swept again instead of reading from a block.
    pub closed_bars_swept: u64,
    pub blocks_built: u64,
    /// Closed bars whose bubbles and reductions a build settled again
    /// instead of reading them from a block.
    pub closed_mark_bars: u64,
    pub mark_blocks_built: u64,
}

impl HeatBlockStats {
    /// The work done since `earlier` was read.
    #[must_use]
    pub fn since(self, earlier: Self) -> Self {
        Self {
            closed_bars_swept: self
                .closed_bars_swept
                .saturating_sub(earlier.closed_bars_swept),
            blocks_built: self.blocks_built.saturating_sub(earlier.blocks_built),
            closed_mark_bars: self
                .closed_mark_bars
                .saturating_sub(earlier.closed_mark_bars),
            mark_blocks_built: self
                .mark_blocks_built
                .saturating_sub(earlier.mark_blocks_built),
        }
    }
}

/// The settled heat of sealed bars, keyed by bar open ([`HeatBlock`]), and
/// their bubbles and reductions ([`marks::MarkBlock`]).
#[derive(Debug, Default)]
pub struct HeatBlocks {
    epoch: Option<BlockEpoch>,
    blocks: BTreeMap<i64, Arc<HeatBlock>>,
    marks: marks::MarkBlocks,
    stats: HeatBlockStats,
}

/// A stretch of the window no block holds, swept at this build.
struct Fresh {
    from_ms: i64,
    to_ms: i64,
    pieces: Vec<Piece>,
    events: Vec<LiquidityEvent>,
}

impl HeatBlocks {
    #[must_use]
    pub fn stats(&self) -> HeatBlockStats {
        self.stats
    }

    /// Forget every block that ends after `from_ms`: a fact arrived there.
    pub(crate) fn drop_from(&mut self, from_ms: i64) {
        self.blocks.retain(|_, block| block.end_ms <= from_ms);
        self.marks.drop_from(from_ms);
    }

    pub(crate) fn clear(&mut self) {
        self.blocks.clear();
        self.marks.clear();
    }

    /// The block of the bar that opens at `open_ms`, if one is kept.
    #[cfg(test)]
    pub(crate) fn block(&self, open_ms: i64) -> Option<&HeatBlock> {
        self.blocks.get(&open_ms).map(Arc::as_ref)
    }

    /// The marks block of the bar that opens at `open_ms`, if one is kept.
    #[cfg(test)]
    pub(crate) fn mark_block(&self, open_ms: i64) -> Option<&marks::MarkBlock> {
        self.marks.block(open_ms)
    }

    /// The window's heat: blocks where they exist, a sweep elsewhere, and a
    /// new block for each sealed bar that sweep covered.
    pub(super) fn assemble(&mut self, ask: &HeatAsk<'_>) -> SettledHeat {
        if ask.end_ms <= ask.start_ms {
            return SettledHeat::default();
        }
        let lane_form = ask.timeline.lane_start_ms().is_some();
        let epoch = Some(BlockEpoch {
            grouping: ask.grouping,
            prices: ask.prices,
            lane_form,
            events: ask.events,
        });
        if self.epoch != epoch {
            self.blocks.clear();
            self.epoch = epoch;
        }
        // Runs at or before the floor are evicted, or soon will be: a block
        // there would keep heat the history no longer has. Retention or a
        // cap also restarts every standing run at its cutoff
        // (`retained_from_ms`), so a date a block keeps from before it is
        // read at the cutoff, as a sweep now reads it (`restarted`); a run
        // that ended keeps its earlier date, which reads the same scale,
        // the one in force at the cutoff (`truncate_before`).
        let restarted = ask
            .history
            .book_eviction()
            .map(|eviction| eviction.retained_from_ms);
        let floor = [
            ask.history.retention_start_ms(),
            ask.history.runs_evicted_through_ms(),
            restarted,
        ]
        .into_iter()
        .flatten()
        .max();
        let restarted = restarted.unwrap_or(i64::MIN);
        if let Some(floor) = floor {
            self.blocks = self.blocks.split_off(&floor.saturating_add(1));
        }
        let sealed = seal_from_ms(ask.history, ask.timeline)
            .zip(ask.history.latest_book_ms())
            .map(|(seal, book)| seal.min(book));
        let last_slot = ask.timeline.len().checked_sub(1);
        let storable = |slot: &SlotSpan| {
            Some(slot.index) != last_slot
                && slot.start_ms >= ask.start_ms
                && slot.end_ms <= ask.end_ms
                && floor.is_none_or(|floor| slot.start_ms > floor)
                && sealed.is_some_and(|sealed| slot.end_ms <= sealed)
        };
        let slots: Vec<SlotSpan> = ask
            .timeline
            .slots_between(ask.start_ms, ask.end_ms)
            .collect();

        // The first unbroken stretch of bars with a block; the rest is swept.
        let mut served: Vec<(SlotSpan, Arc<HeatBlock>)> = Vec::new();
        for slot in &slots {
            match self
                .blocks
                .get(&slot.start_ms)
                .filter(|block| block.end_ms == slot.end_ms && storable(slot))
            {
                Some(block) => served.push((*slot, Arc::clone(block))),
                None if served.is_empty() => {}
                None => break,
            }
        }
        let (served_from, served_to) = match (served.first(), served.last()) {
            (Some(first), Some(last)) => (first.0.start_ms, last.0.end_ms),
            _ => (ask.end_ms, ask.end_ms),
        };
        let fresh: Vec<Fresh> = [(ask.start_ms, served_from), (served_to, ask.end_ms)]
            .into_iter()
            .filter(|(from, to)| to > from)
            .map(|(from_ms, to_ms)| sweep(ask, from_ms, to_ms))
            .collect();
        let swept_closed = slots
            .iter()
            .filter(|slot| Some(slot.index) != last_slot)
            .filter(|slot| {
                fresh
                    .iter()
                    .any(|part| slot.start_ms < part.to_ms && slot.end_ms > part.from_ms)
            })
            .count();
        self.stats.closed_bars_swept = self
            .stats
            .closed_bars_swept
            .saturating_add(swept_closed as u64);

        let mut rows = PriceRows::new(ask.grouping, ask.prices);
        let mut heat = SettledHeat::default();
        // Lane form: fresh summary bands, by slot, before the blocks' join.
        let fresh_summary = if lane_form {
            fresh_lane_heat(ask, &fresh, &mut rows, &mut heat.run_quantities)
        } else {
            Vec::new()
        };
        for part in &fresh {
            let sealed: Vec<SlotSpan> = slots
                .iter()
                .filter(|slot| {
                    storable(slot) && slot.start_ms >= part.from_ms && slot.end_ms <= part.to_ms
                })
                .copied()
                .collect();
            let built = build_blocks(&sealed, part, &fresh_summary, &mut rows, lane_form);
            for (slot, block) in sealed.iter().zip(built) {
                self.blocks.insert(slot.start_ms, Arc::new(block));
                self.stats.blocks_built = self.stats.blocks_built.saturating_add(1);
            }
        }

        if lane_form {
            let first_served = served.first().map_or(usize::MAX, |(slot, _)| slot.index);
            let split = fresh_summary.partition_point(|(index, _)| *index < first_served);
            let (before, after) = fresh_summary.split_at(split);
            heat.drafts.reserve(fresh_summary.len());
            heat.drafts
                .extend(before.iter().map(|(_, draft)| draft.clone()));
            for (slot, block) in &served {
                let (x0, x1) = ask.timeline.slot_bounds(slot.index);
                heat.drafts
                    .extend(block.summary.iter().map(|draft| DraftCell {
                        x0,
                        x1,
                        at_ms: draft.at_ms.max(restarted),
                        ..draft.clone()
                    }));
            }
            heat.drafts
                .extend(after.iter().map(|(_, draft)| draft.clone()));
            for (offset, (_, block)) in served.iter().enumerate() {
                heat.run_quantities.extend_from_slice(&block.starts);
                // A run the window's own start cuts counts once, here.
                if offset == 0 && served_from == ask.start_ms {
                    heat.run_quantities.extend_from_slice(&block.carried_in);
                }
            }
        } else {
            let runs = stitch(ask, &fresh, &served, restarted);
            heat.drafts.reserve(runs.len());
            for run in runs {
                let Some((y0, y1)) = rows.get(run.price_bucket) else {
                    continue;
                };
                if let (Some(x0), Some(x1)) = (
                    ask.timeline.locate_clamped(run.start_ms),
                    ask.timeline.locate_clamped(run.end_ms),
                ) && x1.normalized > x0.normalized
                {
                    heat.run_quantities.push(run.quantity);
                    heat.drafts
                        .push(run_draft(&run, x0.normalized, x1.normalized, y0, y1));
                }
            }
        }

        heat.events = joined_events(ask.start_ms, &fresh, served_from, &served);
        heat
    }
}

/// The reductions of the swept head, the blocks and the swept tail, which
/// are disjoint and ordered in time, so the join stays in the sweep's order.
/// A reduction at the window's very start is a clip, never an observation.
fn joined_events(
    start_ms: i64,
    fresh: &[Fresh],
    served_from: i64,
    served: &[(SlotSpan, Arc<HeatBlock>)],
) -> Vec<LiquidityEvent> {
    let mut parts = fresh.iter();
    let head = parts.next().filter(|part| part.from_ms < served_from);
    let tail = head.map_or_else(|| fresh.first(), |_| parts.next());
    let stretches = head
        .into_iter()
        .map(|part| part.events.as_slice())
        .chain(served.iter().map(|(_, block)| block.events.as_slice()))
        .chain(tail.into_iter().map(|part| part.events.as_slice()));
    let mut events = Vec::with_capacity(stretches.clone().map(<[_]>::len).sum());
    for stretch in stretches {
        let from = stretch.partition_point(|event| event.timestamp_ms <= start_ms);
        events.extend_from_slice(&stretch[from..]);
    }
    events
}

/// Sweep `[from_ms, to_ms)` from one millisecond earlier, so a change at
/// `from_ms` is observed against what stood before it, and cut the runs at
/// `from_ms`.
fn sweep(ask: &HeatAsk<'_>, from_ms: i64, to_ms: i64) -> Fresh {
    let start_ms = from_ms.saturating_sub(1);
    let grouped = sweep_grouped_runs(
        ask.history.runs_intersecting(start_ms, to_ms),
        ask.coverage.iter(),
        ask.grouping,
        GroupingWindow {
            start_ms,
            end_ms: to_ms,
            open_run_end_ms: ask.open_run_end_ms,
            price_low: ask.prices.low,
            price_high: ask.prices.high,
        },
    );
    let pieces = grouped
        .runs
        .into_iter()
        .filter(|run| run.end_ms > from_ms)
        .map(|mut run| {
            let continues = run.start_ms < from_ms;
            run.start_ms = run.start_ms.max(from_ms);
            Piece { run, continues }
        })
        .collect();
    let events = if ask.events {
        liquidity_events(&grouped.transitions)
    } else {
        Vec::new()
    };
    Fresh {
        from_ms,
        to_ms,
        pieces,
        events,
    }
}

/// One bar slot's resting liquidity: every size each level showed in it and
/// for how long ([`SlotHeat::standing_quantity`]).
struct SlotHeat {
    generation: u64,
    /// Σ quantity × milliseconds it was displayed for, inside this bar, and
    /// Σ peak × milliseconds.
    weighted: (Decimal, Decimal),
    /// Each run's size, peak and the milliseconds of this bar it covered.
    stands: Vec<(Decimal, Decimal, i64)>,
    /// The bar's own duration.
    span_ms: i64,
    /// When the level last changed inside this bar: what dates its colour.
    since_ms: i64,
    y0: f64,
    y1: f64,
}

impl SlotHeat {
    /// The largest size the level held, or exceeded, for
    /// [`constants::SLOT_WALL_STANDING_MS`] of the bar (the whole bar when it is
    /// shorter): the wall the tape drew at its own size, not the bar's average. A level
    /// that never stood that long reads by presence, `weighted / span_ms`, so a brief
    /// touch stays faint. Returns the quantity and its peak.
    fn standing_quantity(mut self) -> (Decimal, Decimal) {
        let needed = constants::SLOT_WALL_STANDING_MS.min(self.span_ms);
        self.stands.sort_by_key(|stand| std::cmp::Reverse(stand.0));
        let mut stood = 0_i64;
        for (quantity, peak, overlap) in &self.stands {
            stood = stood.saturating_add(*overlap);
            if stood >= needed {
                return (*quantity, *peak);
            }
        }
        let span = Decimal::from(self.span_ms);
        (self.weighted.0 / span, self.weighted.1 / span)
    }
}

/// The swept stretches' summary bands, one per slot, side and level, with
/// their slot index, in slot order; pushes each drawn run's quantity once.
///
/// A slot is timeless, so drawing sub-bar runs inside it would invent a
/// clock: with a tape on screen the tape keeps the runs, and each slot one
/// band per level, at the largest size that stood there for a second. The
/// run's bands on the tape are the live half's (`lane_heat`); it still counts
/// toward the scale both panes are coloured on.
fn fresh_lane_heat(
    ask: &HeatAsk<'_>,
    fresh: &[Fresh],
    rows: &mut PriceRows,
    run_quantities: &mut Vec<Decimal>,
) -> Vec<(usize, DraftCell)> {
    let timeline = ask.timeline;
    let mut summary: BTreeMap<(usize, Decimal, RestingSide), SlotHeat> = BTreeMap::new();
    for part in fresh {
        // Only the window's first stretch owns the runs carried into it.
        let owns_carried = part.from_ms == ask.start_ms;
        for Piece { run, continues } in &part.pieces {
            let Some((y0, y1)) = rows.get(run.price_bucket) else {
                continue;
            };
            let mut drawn = false;
            for span in timeline.slots_between(run.start_ms, run.end_ms) {
                let overlap = run
                    .end_ms
                    .min(span.end_ms)
                    .saturating_sub(run.start_ms.max(span.start_ms));
                if overlap <= 0 {
                    continue;
                }
                let entry = summary
                    .entry((span.index, run.price_bucket, run.side))
                    .or_insert(SlotHeat {
                        generation: run.generation,
                        weighted: (Decimal::ZERO, Decimal::ZERO),
                        stands: Vec::new(),
                        span_ms: (span.end_ms - span.start_ms).max(1),
                        since_ms: run.since_ms,
                        y0,
                        y1,
                    });
                let overlap_ms = Decimal::from(overlap);
                entry.weighted = (
                    entry
                        .weighted
                        .0
                        .saturating_add(run.quantity.saturating_mul(overlap_ms)),
                    entry
                        .weighted
                        .1
                        .saturating_add(run.peak.saturating_mul(overlap_ms)),
                );
                entry.stands.push((run.quantity, run.peak, overlap));
                entry.generation = entry.generation.max(run.generation);
                entry.since_ms = entry.since_ms.max(run.since_ms);
                drawn = true;
            }
            if let (Some(x0), Some(x1)) = (
                timeline.locate_in_lane_clamped(run.start_ms),
                timeline.locate_in_lane_clamped(run.end_ms),
            ) && x1.normalized > x0.normalized
            {
                drawn = true;
            }
            if drawn && (!continues || owns_carried) {
                run_quantities.push(run.quantity);
            }
        }
    }
    summary
        .into_iter()
        .map(|((index, price_bucket, side), heat)| {
            let (x0, x1) = timeline.slot_bounds(index);
            let (generation, y0, y1, at_ms) = (heat.generation, heat.y0, heat.y1, heat.since_ms);
            let (quantity, peak) = heat.standing_quantity();
            let draft = DraftCell {
                generation,
                side,
                price_bucket,
                quantity,
                peak,
                x0,
                x1,
                y0,
                y1,
                at_ms,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            };
            (index, draft)
        })
        .collect()
}

/// The blocks of `slots`, sealed bars inside the stretch `part` swept, each
/// cut from it in one pass over its runs.
fn build_blocks(
    slots: &[SlotSpan],
    part: &Fresh,
    fresh_summary: &[(usize, DraftCell)],
    rows: &mut PriceRows,
    lane_form: bool,
) -> Vec<HeatBlock> {
    let mut cut: Vec<Vec<Piece>> = vec![Vec::new(); slots.len()];
    for piece in &part.pieces {
        if rows.get(piece.run.price_bucket).is_none() {
            continue;
        }
        let first = slots.partition_point(|slot| slot.end_ms <= piece.run.start_ms);
        for (offset, slot) in slots[first..].iter().enumerate() {
            if slot.start_ms >= piece.run.end_ms {
                break;
            }
            let mut run = piece.run.clone();
            let continues = run.start_ms < slot.start_ms || piece.continues;
            run.start_ms = run.start_ms.max(slot.start_ms);
            run.end_ms = run.end_ms.min(slot.end_ms);
            cut[first + offset].push(Piece { run, continues });
        }
    }
    slots
        .iter()
        .zip(cut)
        .map(|(slot, mut pieces)| {
            // One order whichever sweep cut the bar, so a block is the same
            // built at its seal or late.
            pieces.sort_unstable_by(|a, b| sweep_order(&a.run, &b.run));
            let (carried, started): (Vec<&Piece>, Vec<&Piece>) =
                pieces.iter().partition(|piece| piece.continues);
            let from = fresh_summary.partition_point(|(index, _)| *index < slot.index);
            let to = fresh_summary.partition_point(|(index, _)| *index <= slot.index);
            let events_from = part
                .events
                .partition_point(|event| event.timestamp_ms < slot.start_ms);
            let events_to = part
                .events
                .partition_point(|event| event.timestamp_ms < slot.end_ms);
            HeatBlock {
                end_ms: slot.end_ms,
                // Where the slot sits is the view's, read again at assembly.
                summary: fresh_summary[from..to]
                    .iter()
                    .map(|(_, draft)| DraftCell {
                        x0: 0.0,
                        x1: 0.0,
                        ..draft.clone()
                    })
                    .collect(),
                starts: started.iter().map(|piece| piece.run.quantity).collect(),
                carried_in: carried.iter().map(|piece| piece.run.quantity).collect(),
                pieces: if lane_form { Vec::new() } else { pieces },
                events: part.events[events_from..events_to].to_vec(),
            }
        })
        .collect()
}

/// The order a sweep lists its runs in.
fn sweep_order(a: &VisualLiquidityRun, b: &VisualLiquidityRun) -> std::cmp::Ordering {
    (a.start_ms, a.end_ms, a.generation, a.side, a.price_bucket).cmp(&(
        b.start_ms,
        b.end_ms,
        b.generation,
        b.side,
        b.price_bucket,
    ))
}

/// The window's runs, joined across the edges where one stretch or block
/// cut them, in the sweep's order.
fn stitch(
    ask: &HeatAsk<'_>,
    fresh: &[Fresh],
    served: &[(SlotSpan, Arc<HeatBlock>)],
    restarted: i64,
) -> Vec<VisualLiquidityRun> {
    let mut stretches: Vec<(i64, &[Piece])> = fresh
        .iter()
        .map(|part| (part.from_ms, part.pieces.as_slice()))
        .chain(
            served
                .iter()
                .map(|(slot, block)| (slot.start_ms, block.pieces.as_slice())),
        )
        .collect();
    stretches.sort_by_key(|(from_ms, _)| *from_ms);
    let mut runs: Vec<VisualLiquidityRun> = Vec::new();
    // The runs ending where the next stretch begins, by level.
    let mut ending: BTreeMap<(u64, RestingSide, Decimal), usize> = BTreeMap::new();
    for (from_ms, pieces) in stretches {
        let mut next = BTreeMap::new();
        for Piece { run, continues } in pieces {
            let run = &VisualLiquidityRun {
                since_ms: run.since_ms.max(restarted),
                ..run.clone()
            };
            let key = (run.generation, run.side, run.price_bucket);
            let joined = (*continues && run.start_ms == from_ms && from_ms > ask.start_ms)
                .then(|| ending.get(&key).copied())
                .flatten()
                .filter(|&index| {
                    let before: &VisualLiquidityRun = &runs[index];
                    before.end_ms == from_ms
                        && before.quantity == run.quantity
                        && before.peak == run.peak
                        && before.since_ms == run.since_ms
                });
            let index = match joined {
                Some(index) => {
                    runs[index].end_ms = run.end_ms;
                    index
                }
                None => {
                    runs.push(run.clone());
                    runs.len() - 1
                }
            };
            next.insert(key, index);
        }
        ending = next;
    }
    runs.sort_unstable_by(sweep_order);
    runs
}

/// A run drawn where it happened, without a tape.
fn run_draft(run: &VisualLiquidityRun, x0: f64, x1: f64, y0: f64, y1: f64) -> DraftCell {
    DraftCell {
        generation: run.generation,
        side: run.side,
        price_bucket: run.price_bucket,
        quantity: run.quantity,
        peak: run.peak,
        x0,
        x1,
        y0,
        y1,
        at_ms: run.since_ms,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    }
}
