//! Closed bars' settled heat, swept once into blocks and reused.
//!
//! Contract: [`HeatBlocks::assemble`] returns the drafts, run quantities and
//! reductions one sweep of the whole window returns; under a native tape,
//! of the bars alone, as the book outside them is drawn in no slot and its
//! reductions are handed from the log ([`reductions`]). A bar sealed by the
//! tape's own rule ([`super::seal_from_ms`], never before the book passed
//! it) is swept once into a [`HeatBlock`] keyed by its span under a
//! [`BlockEpoch`] compared by value; every later build sweeps only what no
//! block holds (the open zone, a bar the window clips, a bar never sealed
//! here) and stitches the pieces, and of the forming bar only the book that
//! arrived since ([`growing`]). A window with more book to read than one
//! build may take is read in pieces first ([`pieces`]). Without a tape each bar a block fits is
//! drawn from its tile ([`tiles`]): its bands coloured and capped once, in
//! the bar's own time, and placed by the painter, so a drag along the bars
//! places none. The coverage gaps are never cached. A reduction
//! id collision (a 64-bit hash) is stepped within one stretch only, where
//! one sweep stepped it across the window. Each bar's bubbles and
//! reductions are kept beside its heat where bars are independent, else the
//! window's whole ([`marks`]). Owner: the
//! settled half's build ([`super::project_settled_grouped`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rust_decimal::Decimal;

use super::ReductionFloor;
use super::constants;
use super::heat_cells::{DraftCell, HeatKey, PriceRows};
use super::heat_tiles::HeatTile;
use super::model::PriceWindow;
use super::tape_reuse::seal_from_ms;
use crate::cache_epoch::CacheEpoch;
use crate::grouping::{EffectiveGrouping, GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::history::{CoverageSegment, RestingSide};
use crate::interaction::{LiquidityEvent, liquidity_events};
use crate::timeline::{BarTimeline, SlotSpan};
use crate::{HeatmapConfig, LiquidityHistory};

mod growing;
mod marks;
mod near;
mod pieces;
mod reductions;
mod standing;
mod strongest;
mod tiles;
pub(super) use marks::{MarkAsk, SettledMarks};
pub(crate) use pieces::{BookRead, PIECE_RUNS, ReadyBars};
pub(super) use reductions::Handed;
use standing::Standing;
use strongest::Strongest;
pub(super) use tiles::ColourKey;

/// Everything a block's content depends on besides its bar's span, compared
/// by value: no revision counter, so an equal view finds its blocks again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockEpoch {
    /// The history's epoch ([`LiquidityHistory::epoch`]): a snapshot, a
    /// gap or a regroup drops every block.
    history: u64,
    grouping: EffectiveGrouping,
    /// The held price rows' window: where each band's rows fall.
    prices: PriceWindow,
    /// A tape on screen: each bar draws summary bands, not its runs.
    lane_form: bool,
    events: bool,
    /// The most bands a window draws, so the most runs a bar keeps.
    cells: usize,
}

/// The settings a closed bar's tile and marks read: all but the painter's
/// and the tape's view (its window and width), which a wheel notch moves.
pub(super) fn settled_settings(config: &HeatmapConfig) -> HeatmapConfig {
    let mut settings = config.without_painter_only();
    settings.live_lane.window = Default::default();
    settings.live_lane.width_share = Default::default();
    settings
}

/// One sealed bar's settled heat over `[open, end_ms)`.
#[derive(Debug, PartialEq)]
pub(crate) struct HeatBlock {
    end_ms: i64,
    /// The bar's summary bands, lane form only, `x` left for the slot the
    /// bar is drawn in.
    summary: Vec<DraftCell>,
    /// The runs inside the bar, cut at its edges; without a tape only.
    runs: Strongest,
    /// The reductions observed inside the bar, before correlation.
    events: Vec<LiquidityEvent>,
    /// The first instant of a bar whose oldest book was evicted while it
    /// formed ([`growing`]): it draws what was read, not what is stored.
    held_from_ms: Option<i64>,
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
    /// Whether no settled print can match one: only those drawn without a
    /// match are then handed on.
    pub(super) unmatched_only: bool,
    /// `[start_ms, end_ms)`: the window one sweep would cover.
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) open_run_end_ms: i64,
    /// What a sealed bar's bands are coloured against.
    pub(super) key: HeatKey<'a>,
    /// The most bands one sealed bar's tile keeps ([`tiles`]).
    pub(super) tile_cap: usize,
    /// The history's epoch and the settings a closed bar reads
    /// ([`settled_settings`]): what every block, tile and mark keys on.
    pub(super) epoch: CacheEpoch,
    pub(super) read: BookRead,
}

impl HeatAsk<'_> {
    /// Whether `event` is on the price rows it draws.
    fn draws(&self, event: &LiquidityEvent) -> bool {
        event.price_bucket + self.grouping.bucket_width > self.prices.low
            && event.price_bucket < self.prices.high
    }
}

/// The settled half's heat before colour and cap.
#[derive(Debug, Default)]
pub(super) struct SettledHeat {
    /// The bands no tile holds, placed on the window.
    pub(super) drafts: Vec<DraftCell>,
    /// The sealed bars' tiles, in slot order, and the bands their cap left out.
    pub(super) tiles: Vec<HeatTile>,
    pub(super) tile_dropped: usize,
    /// Reductions in time order, before correlation.
    pub(super) events: Vec<LiquidityEvent>,
    /// Where the heat of the bar the eviction floor is inside begins, when
    /// its sums kept what was evicted.
    pub(super) held_from_ms: Option<i64>,
    /// Whether `events` holds the live half's too; else they come from the
    /// log ([`HeatBlocks::hand_reductions`]).
    pub(super) holds_last_bar: bool,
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
    /// Prints the builds read to settle closed bars' bubbles.
    pub settled_prints_walked: u64,
    /// Bands a build placed: the window's swept bands, and those of each
    /// tile it built. A drag over bars whose tiles stand places none.
    pub cells_placed: u64,
    pub tiles_built: u64,
    /// Book runs the builds' sweeps read: what new history costs a build.
    pub runs_swept: u64,
    /// Builds that read one piece of a window ([`pieces`]) and drew no more.
    pub pieces_read: u64,
    /// Builds that read the forming bar from its open instead of adding
    /// what arrived, and why the last did.
    pub open_bar_reads: u64,
    pub open_bar_cause: Option<&'static str>,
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
            settled_prints_walked: self
                .settled_prints_walked
                .saturating_sub(earlier.settled_prints_walked),
            cells_placed: self.cells_placed.saturating_sub(earlier.cells_placed),
            tiles_built: self.tiles_built.saturating_sub(earlier.tiles_built),
            runs_swept: self.runs_swept.saturating_sub(earlier.runs_swept),
            pieces_read: self.pieces_read.saturating_sub(earlier.pieces_read),
            open_bar_reads: self.open_bar_reads.saturating_sub(earlier.open_bar_reads),
            open_bar_cause: (self.open_bar_cause)
                .filter(|_| self.open_bar_reads > earlier.open_bar_reads),
        }
    }

    fn read_open_bar(&mut self, cause: &'static str) {
        self.open_bar_reads = self.open_bar_reads.saturating_add(1);
        self.open_bar_cause = Some(cause);
    }
}

/// A sealed bar's `(open_ms, end_ms)`: Tick bars can share an open, and
/// the last of them spans the whole group.
type BarKey = (i64, i64);

/// The settled heat of sealed bars, keyed by bar span ([`HeatBlock`]), and
/// their bubbles and reductions ([`marks::MarkBlock`]).
#[derive(Debug, Default)]
pub struct HeatBlocks {
    epoch: Option<BlockEpoch>,
    blocks: BTreeMap<BarKey, Arc<HeatBlock>>,
    tiles: tiles::Tiles,
    marks: marks::MarkBlocks,
    near: near::NearPrints,
    reductions: reductions::ReductionLog,
    growing: growing::GrowingBars,
    stats: HeatBlockStats,
    /// Every build sweeps its whole window and draws no tile: the one sweep
    /// tests compare the blocks and tiles against.
    #[cfg(test)]
    untiled: bool,
    /// Every build reads the forming bar whole.
    #[cfg(test)]
    whole_open_bar: bool,
}

/// A stretch of the window no block holds, swept at this build.
struct Fresh {
    from_ms: i64,
    to_ms: i64,
    pieces: Vec<Piece>,
    events: Vec<LiquidityEvent>,
    /// Book runs the sweep read.
    runs_read: u64,
}

impl Fresh {
    /// The same stretch's runs with `cuts`, disjoint `[from, to)` spans in
    /// time order, cut out: a piece the cut splits continues past it. No
    /// reductions: they are joined from the stretches themselves.
    fn outside(&self, cuts: &[(i64, i64)]) -> Self {
        let mut pieces = Vec::with_capacity(self.pieces.len());
        for piece in &self.pieces {
            let mut from = piece.run.start_ms;
            let first = cuts.partition_point(|(_, to)| *to <= from);
            for &(cut_from, cut_to) in &cuts[first..] {
                if cut_from >= piece.run.end_ms {
                    break;
                }
                if cut_from > from {
                    pieces.push(piece.clipped(from, cut_from));
                }
                from = from.max(cut_to);
            }
            if from < piece.run.end_ms {
                pieces.push(piece.clipped(from, piece.run.end_ms));
            }
        }
        Self {
            from_ms: self.from_ms,
            to_ms: self.to_ms,
            pieces,
            events: Vec::new(),
            runs_read: 0,
        }
    }

    /// Its reductions outside `cuts`, by the stretch they were observed in.
    fn events_outside(&self, cuts: &[(i64, i64)]) -> Vec<(i64, &[LiquidityEvent])> {
        let at = |ms: i64| self.events.partition_point(|event| event.timestamp_ms < ms);
        (growing::without(vec![(self.from_ms, self.to_ms)], cuts).into_iter())
            .map(|(from_ms, to_ms)| (from_ms, &self.events[at(from_ms)..at(to_ms)]))
            .collect()
    }
}

impl Piece {
    /// The piece over `[from, to)`, inside it; one cut after its start
    /// continues.
    fn clipped(&self, from: i64, to: i64) -> Self {
        Self {
            run: VisualLiquidityRun {
                start_ms: from,
                end_ms: to,
                ..self.run.clone()
            },
            continues: self.continues || from > self.run.start_ms,
        }
    }
}

impl HeatBlocks {
    #[must_use]
    pub fn stats(&self) -> HeatBlockStats {
        self.stats
    }

    /// Blocks that serve nothing: every build is one sweep of its window.
    #[cfg(test)]
    pub(crate) fn untiled() -> Self {
        Self {
            untiled: true,
            ..Self::default()
        }
    }

    /// Blocks that read the forming bar whole at every build.
    #[cfg(test)]
    pub(crate) fn whole_open_bar() -> Self {
        Self {
            whole_open_bar: true,
            ..Self::default()
        }
    }

    /// Blocks that hold only the heat of bars whose first book was evicted
    /// from `history`: what no other blocks can read there again.
    #[cfg(test)]
    pub(crate) fn evicted(&self, history: &LiquidityHistory) -> Self {
        let Some(floor) = floor_ms(history) else {
            return Self::default();
        };
        let held = |block: &Arc<HeatBlock>| block.held_from_ms.is_some();
        Self {
            epoch: self.epoch,
            blocks: (self.blocks.iter())
                .filter(|(_, block)| held(block))
                .map(|(key, block)| (*key, Arc::clone(block)))
                .collect(),
            growing: self.growing.evicted(floor),
            ..Self::default()
        }
    }

    /// Whether the forming bar adds up across builds.
    fn grows(&self) -> bool {
        #[cfg(test)]
        if self.whole_open_bar {
            return false;
        }
        self.serves()
    }

    /// Whether a kept block may draw its bar.
    fn serves(&self) -> bool {
        #[cfg(test)]
        if self.untiled {
            return false;
        }
        true
    }

    /// The first kept block of a bar that opens at `open_ms`.
    #[cfg(test)]
    pub(crate) fn block(&self, open_ms: i64) -> Option<&HeatBlock> {
        (self.blocks.range((open_ms, i64::MIN)..=(open_ms, i64::MAX)))
            .next()
            .map(|(_, block)| block.as_ref())
    }

    /// How many blocks are kept at `open_ms`.
    #[cfg(test)]
    pub(crate) fn blocks_at(&self, open_ms: i64) -> usize {
        (self.blocks.range((open_ms, i64::MIN)..=(open_ms, i64::MAX))).count()
    }

    /// Where the first kept block of a bar opening at `open_ms` ends.
    #[cfg(test)]
    pub(crate) fn block_end_ms(&self, open_ms: i64) -> Option<i64> {
        self.block(open_ms).map(|block| block.end_ms)
    }

    /// The marks block of the bar that opens at `open_ms`, if one is kept.
    #[cfg(test)]
    pub(crate) fn mark_block(&self, open_ms: i64) -> Option<&marks::MarkBlock> {
        self.marks.block(open_ms)
    }

    /// The window's heat: blocks where they exist, a sweep elsewhere, and a
    /// new block for each sealed bar that sweep covered. `Err` when more
    /// than [`HeatAsk::read`] was still to be read: one piece of it was, and
    /// those bars can be drawn.
    pub(super) fn assemble(&mut self, ask: &HeatAsk<'_>) -> Result<SettledHeat, ReadyBars> {
        if ask.end_ms <= ask.start_ms {
            return Ok(SettledHeat::default());
        }
        let lane_form = ask.timeline.lane_start_ms().is_some();
        let epoch = BlockEpoch {
            history: ask.epoch.history,
            grouping: ask.grouping,
            prices: ask.prices,
            lane_form,
            events: ask.events,
            cells: ask.history.config().max_visible_cells,
        };
        if self.epoch != Some(epoch) {
            self.blocks.clear();
            self.tiles.clear();
            self.epoch = Some(epoch);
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
            .map_or(i64::MIN, |eviction| eviction.retained_from_ms);
        let floor = floor_ms(ask.history);
        if let Some(floor) = floor {
            self.blocks.retain(|(open_ms, end_ms), block| {
                *open_ms > floor || (block.held_from_ms.is_some() && *end_ms > floor)
            });
            self.tiles.keep_blocks(&self.blocks);
        }
        let sealed = seal_from_ms(ask.history, ask.timeline)
            .zip(ask.history.latest_book_ms())
            .map(|(seal, book)| seal.min(book));
        let last_slot = ask.timeline.len().checked_sub(1);
        let slots: Vec<SlotSpan> = ask
            .timeline
            .slots_between(ask.start_ms, ask.end_ms)
            .collect();
        if drop_foreign(&mut self.blocks, &slots) {
            self.tiles.keep_blocks(&self.blocks);
        }
        // Without a tape, a bar whose successor shares its open draws
        // nothing: a sweep places that open in the successor's slot.
        let first_index = slots.first().map_or(0, |slot| slot.index);
        let shadowed = |slot: &SlotSpan| {
            !lane_form
                && slots
                    .get(slot.index - first_index + 1)
                    .is_some_and(|next| next.start_ms == slot.start_ms)
        };
        let closed = |slot: &SlotSpan| {
            !shadowed(slot)
                && Some(slot.index) != last_slot
                && slot.end_ms <= ask.end_ms
                && sealed.is_some_and(|sealed| slot.end_ms <= sealed)
        };
        let stored = |slot: &SlotSpan| {
            slot.start_ms >= ask.start_ms && floor.is_none_or(|floor| slot.start_ms > floor)
        };
        let storable = |slot: &SlotSpan| closed(slot) && stored(slot);
        // A closed slice's last bar is never stored from this window, whose
        // seal stops short of its end, but a block sealed from another one
        // still draws it, cut at the slot's end (a fact arriving later drops
        // the block). A summary band fills its slot, so with a tape only a
        // block ending with it does.
        let serves = self.serves();
        let fits = |slot: &SlotSpan, block: &HeatBlock| {
            serves
                && ((block.end_ms == slot.end_ms
                    && closed(slot)
                    && (stored(slot) || block.held_from_ms.is_some()))
                    || (Some(slot.index) == last_slot
                        && if lane_form {
                            block.end_ms == slot.end_ms
                        } else {
                            slot.end_ms == ask.end_ms && block.end_ms >= slot.end_ms
                        }
                        && stored(slot)))
        };
        let kept = |blocks: &BTreeMap<BarKey, Arc<HeatBlock>>, slot: &SlotSpan| {
            (blocks.range((slot.start_ms, slot.end_ms)..=(slot.start_ms, i64::MAX)))
                .map(|(_, block)| block)
                .find(|block| fits(slot, block))
                .cloned()
        };

        // Bars sharing an open share its time, which the last of them spans
        // whole: such a group is read from its blocks or swept as one. Only
        // the gaps between the groups read from blocks are swept.
        let mut served: Vec<(SlotSpan, Arc<HeatBlock>)> = Vec::new();
        let mut gaps: Vec<(i64, i64)> = Vec::new();
        // Under a native tape no slot draws the book outside the bars, and
        // the reductions the live half is handed come from the log
        // ([`reductions`]): only the bars are read, and the marks' context
        // after them, so a build costs what the bars hold however long the
        // tape is or far back the bars are.
        let config = ask.history.config();
        let (read_from, read_to) = match (slots.first(), slots.last()) {
            (Some(first), Some(last)) if lane_form && config.native_tape() => (
                first.start_ms.max(ask.start_ms),
                (last.end_ms.saturating_add(marks::context_ms(config, false))).min(ask.end_ms),
            ),
            _ => (ask.start_ms, ask.end_ms),
        };
        let mut swept_from = read_from;
        for group in slots.chunk_by(|a, b| a.start_ms == b.start_ms) {
            let whole = (group.iter())
                .filter(|slot| !shadowed(slot))
                .all(|slot| kept(&self.blocks, slot).is_some());
            let Some((span, block)) = group
                .last()
                .filter(|_| whole)
                .and_then(|span| Some((span, kept(&self.blocks, span)?)))
            else {
                continue;
            };
            if span.start_ms > swept_from {
                gaps.push((swept_from, span.start_ms));
            }
            swept_from = span.end_ms;
            served.push((*span, block));
        }
        if swept_from < read_to {
            gaps.push((swept_from, read_to));
        }
        let grows = self.grows();
        if ask.read == BookRead::SoFar {
            gaps.clear();
        } else if grows {
            let unread: Vec<bool> = (slots.iter())
                .map(|slot| kept(&self.blocks, slot).is_none())
                .collect();
            if let Some(ready) = self.read_piece(ask, (&slots, &unread), (sealed, floor), restarted)
            {
                return Err(ready);
            }
            let blocks = &self.blocks;
            self.growing.advance(
                ask,
                &slots,
                (sealed, floor),
                restarted,
                |slot| kept(blocks, slot).is_some(),
                &mut self.stats,
            );
        }
        let grown = self.growing.within(if grows { &slots } else { &[] });
        let read: Vec<(i64, i64)> = (grown.iter())
            .map(|(slot, bar)| (slot.start_ms, bar.cut_ms))
            .collect();
        let fresh: Vec<Fresh> = (growing::without(gaps, &read).into_iter())
            .map(|(from_ms, to_ms)| sweep(ask, ask.prices, from_ms, to_ms))
            .collect();
        let runs_read: u64 = fresh.iter().map(|part| part.runs_read).sum();
        self.stats.runs_swept = self.stats.runs_swept.saturating_add(runs_read);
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
        let standing = lane_form.then(|| Standing::of(ask)).flatten();
        let fresh_summary = if lane_form {
            let standing = standing.as_ref();
            fresh_lane_heat(ask, &fresh, (&grown, restarted), standing, &mut rows)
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
            let built = build_blocks(&sealed, part, &fresh_summary, &mut rows, epoch);
            for (slot, block) in sealed.iter().zip(built) {
                let key = (slot.start_ms, slot.end_ms);
                self.tiles.forget(key);
                self.blocks.insert(key, Arc::new(block));
                self.stats.blocks_built = self.stats.blocks_built.saturating_add(1);
            }
        }

        // The live half is handed the forming bar's reductions from the log,
        // and a native tape's; any other view has just read them all.
        heat.holds_last_bar = !(lane_form && config.native_tape())
            && (grown.last()).is_none_or(|(slot, bar)| {
                Some(slot.index) != last_slot || bar.cut_ms >= slot.end_ms
            });
        let drawn_before_ms = (ask.timeline.live_boundary_ms())
            .filter(|_| !heat.holds_last_bar)
            .unwrap_or(i64::MAX);
        let held = |(slot, bar): &growing::Grown<'_>| (!stored(slot)).then_some(bar.from_ms);
        let held_from_ms = grown.iter().find_map(held);
        let ended: Vec<(SlotSpan, Option<i64>)> = (grown.iter())
            .filter(|(slot, bar)| closed(slot) && bar.cut_ms == slot.end_ms)
            .map(|bar| (bar.0, held(bar)))
            .collect();
        for (slot, held_from_ms) in ended {
            let summary = slot_summary(&fresh_summary, slot.index);
            let Some(block) = self.growing.close(ask, &slot, summary, held_from_ms) else {
                continue;
            };
            let key = (slot.start_ms, slot.end_ms);
            self.tiles.forget(key);
            self.blocks.insert(key, Arc::new(block));
            self.stats.blocks_built = self.stats.blocks_built.saturating_add(1);
        }
        let grown = self.growing.within(if grows { &slots } else { &[] });

        // Every bar a block now fits is drawn from its tile, built once.
        let tiled: Vec<(SlotSpan, Arc<HeatBlock>)> = slots
            .iter()
            .filter_map(|slot| Some((*slot, kept(&self.blocks, slot)?)))
            .collect();
        heat.held_from_ms = (tiled.iter())
            .find_map(|(_, block)| block.held_from_ms)
            .or(held_from_ms);
        // Heat outlives its evicted book here; a reduction does not: the
        // prints it is matched to are gone, and it would read as unattributed.
        let events_after_ms = (ask.start_ms.saturating_sub(1)).max(floor.unwrap_or(i64::MIN));
        // Where prints match on the candles, a closed bar's reductions near one.
        if !ask.unmatched_only {
            self.near.refresh(ask);
            self.near.keep_blocks(&self.blocks);
        }
        // Of bars sharing an open, the last spans their time.
        let spanning: Vec<&(SlotSpan, Arc<HeatBlock>)> = (tiled.iter().enumerate())
            .filter(|(at, (slot, _))| {
                (tiled.get(at + 1)).is_none_or(|(next, _)| next.start_ms != slot.start_ms)
            })
            .map(|(_, bar)| bar)
            .collect();
        let seam_ms = (ask.timeline.live_boundary_ms()).unwrap_or(i64::MAX);
        let near: Vec<Arc<Vec<LiquidityEvent>>> = (spanning.iter())
            .filter(|(_, block)| !ask.unmatched_only && block.end_ms <= seam_ms)
            .map(|(slot, block)| self.near.of(ask, slot.start_ms, block))
            .collect();
        let whole = spanning.iter().skip(near.len());
        let bars: Vec<(i64, &[LiquidityEvent])> = (near.iter().map(|near| near.as_slice()))
            .chain(whole.map(|(_, block)| block.events.as_slice()))
            .zip(&spanning)
            .map(|(events, (slot, _))| (slot.start_ms, events))
            .collect();
        let spans: Vec<(i64, i64)> = (spanning.iter())
            .map(|(slot, block)| (slot.start_ms, block.end_ms))
            .collect();
        let grown_events =
            (grown.iter()).map(|(slot, bar)| (slot.start_ms, bar.events_before(drawn_before_ms)));
        let swept = fresh.iter().flat_map(|part| part.events_outside(&spans));
        let stretches = bars.into_iter().chain(grown_events).chain(swept).collect();
        heat.events = joined_events(ask, events_after_ms, stretches);
        // A block cut at a closed slice's last print holds reductions past it.
        if (tiled.last()).is_some_and(|(slot, block)| block.end_ms > slot.end_ms) {
            heat.events.retain(|event| event.timestamp_ms < ask.end_ms);
        }
        if lane_form {
            // A sealed bar's summary is coloured and capped once, in its
            // tile: a seal builds the new bar's alone, never every bar's.
            let tiled_slots: BTreeSet<usize> = tiled.iter().map(|(slot, _)| slot.index).collect();
            heat.drafts.extend(
                (fresh_summary.iter())
                    .filter(|(index, _)| !tiled_slots.contains(index))
                    .map(|(_, draft)| draft.clone()),
            );
            if let Some(standing) = &standing {
                (heat.drafts).extend(standing.bands(ask.timeline, &slots, &mut rows));
            }
            for (slot, block) in &tiled {
                let (tile, dropped) =
                    (self.tiles).summary_tile(slot, block, ask, restarted, &mut self.stats);
                heat.tiles.push(tile);
                heat.tile_dropped += dropped;
            }
        } else {
            // The swept stretches keep only what lies outside the tiles.
            let cuts: Vec<(i64, i64)> = tiled
                .iter()
                .map(|(slot, _)| (slot.start_ms, slot.end_ms))
                .collect();
            let mut untiled: Vec<Fresh> = fresh.iter().map(|part| part.outside(&cuts)).collect();
            let open = (grown.iter())
                .filter(|(slot, _)| cuts.binary_search(&(slot.start_ms, slot.end_ms)).is_err());
            let mut outranked: usize = (tiled.iter()).map(|(_, block)| block.runs.dropped).sum();
            for (_, bar) in open {
                untiled.push(bar.read());
                outranked += bar.runs.dropped;
            }
            if config.show_liquidity {
                heat.tile_dropped += outranked;
            }
            let runs = stitch(ask, &untiled, restarted);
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
                    heat.drafts
                        .push(run_draft(&run, (x0.normalized, x1.normalized), (y0, y1)));
                }
            }
            self.stats.cells_placed = self
                .stats
                .cells_placed
                .saturating_add(heat.drafts.len() as u64);
            for (slot, block) in &tiled {
                let (tile, dropped) =
                    self.tiles
                        .tile(slot, block, ask, restarted, &mut rows, &mut self.stats);
                heat.tiles.push(tile);
                heat.tile_dropped += dropped;
            }
        }

        Ok(heat)
    }
}

/// The instant at or before which the book is evicted, or soon will be:
/// retention's start, the newest evicted run's end, and the cutoff a
/// retention or a cap restarted every standing run at.
fn floor_ms(history: &LiquidityHistory) -> Option<i64> {
    [
        history.retention_start_ms(),
        history.runs_evicted_through_ms(),
        (history.book_eviction()).map(|eviction| eviction.retained_from_ms),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// Drop the blocks at an open inside `slots`, short of the last slot's,
/// whose span no slot has: another bar spec built them, and a block built
/// at their open no longer replaces them. Returns whether any went.
fn drop_foreign<V>(blocks: &mut BTreeMap<BarKey, V>, slots: &[SlotSpan]) -> bool {
    let (Some(first), Some(last)) = (slots.first(), slots.last()) else {
        return false;
    };
    let foreign: Vec<BarKey> = (blocks
        .range((first.start_ms, i64::MIN)..(last.start_ms, i64::MIN)))
    .map(|(span, _)| *span)
    .filter(|span| (slots.binary_search_by(|slot| (slot.start_ms, slot.end_ms).cmp(span))).is_err())
    .collect();
    for span in &foreign {
        blocks.remove(span);
    }
    !foreign.is_empty()
}

/// The reductions of the swept stretches, of the bars adding up and of each
/// group's spanning block, which are disjoint, joined in time so they keep
/// the sweep's order.
/// None at or before `after_ms`.
fn joined_events(
    ask: &HeatAsk<'_>,
    after_ms: i64,
    mut stretches: Vec<(i64, &[LiquidityEvent])>,
) -> Vec<LiquidityEvent> {
    stretches.sort_by_key(|(from_ms, _)| *from_ms);
    let mut floor = ReductionFloor::new(ask.history);
    let mut shown =
        |event: &&LiquidityEvent| (!ask.unmatched_only || floor.shows(event)) && ask.draws(event);
    let all = stretches.iter().map(|(_, part)| part.len()).sum();
    // Few are shown without a match, nearly all with one.
    let mut events = Vec::with_capacity(if ask.unmatched_only { 0 } else { all });
    for (_, stretch) in stretches {
        let from = stretch.partition_point(|event| event.timestamp_ms <= after_ms);
        events.extend(stretch[from..].iter().filter(&mut shown).cloned());
    }
    events
}

/// Sweep `[from_ms, to_ms)` from one millisecond earlier, so a change at
/// `from_ms` is observed against what stood before it, and cut the runs at
/// `from_ms`; `prices` are the rows it reads.
fn sweep(ask: &HeatAsk<'_>, prices: PriceWindow, from_ms: i64, to_ms: i64) -> Fresh {
    let start_ms = from_ms.saturating_sub(1);
    let mut runs_read = 0_u64;
    let grouped = sweep_grouped_runs(
        (ask.history.runs_intersecting(start_ms, to_ms)).inspect(|_| runs_read += 1),
        ask.coverage.iter(),
        ask.grouping,
        GroupingWindow {
            start_ms,
            end_ms: to_ms,
            open_run_end_ms: ask.open_run_end_ms,
            price_low: prices.low,
            price_high: prices.high,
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
        runs_read,
    }
}

/// One bar slot's resting liquidity: every size each level showed in it and
/// for how long ([`SlotHeat::standing_quantity`]).
#[derive(Debug, Clone)]
struct SlotHeat {
    generation: u64,
    /// Σ quantity × milliseconds it was displayed for, inside this bar, and
    /// Σ peak × milliseconds.
    weighted: (Decimal, Decimal),
    /// Each run's size, peak and the milliseconds of this bar it covered.
    stands: Vec<(Decimal, Decimal, i64)>,
    /// When the level last changed inside this bar: what dates its colour.
    since_ms: i64,
    /// The newest run added: its generation, size, peak, end and date.
    last: Option<(u64, Decimal, Decimal, i64, i64)>,
}

impl SlotHeat {
    fn new() -> Self {
        Self {
            generation: 0,
            weighted: (Decimal::ZERO, Decimal::ZERO),
            stands: Vec::new(),
            since_ms: i64::MIN,
            last: None,
        }
    }

    /// Add the `overlap` milliseconds `piece` stood in the bar. Pieces come
    /// in time order; one a cut split keeps the date its first part has.
    fn add(&mut self, piece: &Piece, overlap: i64) {
        let run = &piece.run;
        let since_ms = match self.last {
            Some((generation, quantity, peak, end_ms, since_ms))
                if piece.continues
                    && (generation, quantity, peak, end_ms)
                        == (run.generation, run.quantity, run.peak, run.start_ms) =>
            {
                since_ms
            }
            _ => run.since_ms,
        };
        let overlap_ms = Decimal::from(overlap);
        let weighed = |size: Decimal| size.saturating_mul(overlap_ms);
        self.weighted = (
            self.weighted.0.saturating_add(weighed(run.quantity)),
            self.weighted.1.saturating_add(weighed(run.peak)),
        );
        self.stands.push((run.quantity, run.peak, overlap));
        self.generation = self.generation.max(run.generation);
        self.since_ms = self.since_ms.max(since_ms);
        self.last = Some((run.generation, run.quantity, run.peak, run.end_ms, since_ms));
    }

    /// Drop the sizes under those that already stood long enough: no later
    /// run brings them back into [`Self::standing_quantity`].
    fn forget_outranked(&mut self) {
        self.stands.sort_by_key(|stand| std::cmp::Reverse(stand.0));
        let mut stood = 0_i64;
        let ranked = (self.stands.iter()).position(|(.., overlap)| {
            stood = stood.saturating_add(*overlap);
            stood >= constants::SLOT_WALL_STANDING_MS
        });
        if let Some(ranked) = ranked {
            self.stands.truncate(ranked + 1);
        }
    }

    /// The largest size the level held, or exceeded, for
    /// [`constants::SLOT_WALL_STANDING_MS`] of the bar (the whole bar when it is
    /// shorter): the wall the tape drew at its own size, not the bar's average. A level
    /// that never stood that long reads by presence, `weighted / span_ms`, so a brief
    /// touch stays faint. Returns the quantity and its peak.
    fn standing_quantity(mut self, span_ms: i64) -> (Decimal, Decimal) {
        let needed = constants::SLOT_WALL_STANDING_MS.min(span_ms);
        self.stands.sort_by_key(|stand| std::cmp::Reverse(stand.0));
        let mut stood = 0_i64;
        for (quantity, peak, overlap) in &self.stands {
            stood = stood.saturating_add(*overlap);
            if stood >= needed {
                return (*quantity, *peak);
            }
        }
        let span = Decimal::from(span_ms);
        (self.weighted.0 / span, self.weighted.1 / span)
    }
}

/// The summary bands of the swept stretches and of the bars adding up
/// (`grown`, dated from `restarted` on), one per slot, side and level, with
/// their slot index, in slot order.
///
/// A slot is timeless, so drawing sub-bar runs inside it would invent a
/// clock: with a tape on screen the tape keeps the runs, and each slot one
/// band per level, at the largest size that stood there for a second. The
/// run's bands on the tape are the live half's (`lane_heat`).
fn fresh_lane_heat(
    ask: &HeatAsk<'_>,
    fresh: &[Fresh],
    (grown, restarted): (&[growing::Grown<'_>], i64),
    standing: Option<&Standing>,
    rows: &mut PriceRows,
) -> Vec<(usize, DraftCell)> {
    let timeline = ask.timeline;
    let span_ms = |slot: &SlotSpan| (slot.end_ms - slot.start_ms).max(1);
    // Each level's sums and its slot's own duration.
    let mut summary: BTreeMap<(usize, Decimal, RestingSide), (SlotHeat, i64)> = BTreeMap::new();
    for (slot, bar) in grown {
        for ((price_bucket, side), heat) in &bar.levels {
            if rows.get(*price_bucket).is_none() {
                continue;
            }
            let mut heat = heat.clone();
            heat.since_ms = heat.since_ms.max(restarted);
            summary.insert((slot.index, *price_bucket, *side), (heat, span_ms(slot)));
        }
    }
    // A level still open stands through the rest of the bar the book's last
    // update fell in: a print ahead of the next update is no time it was gone.
    let unreached = standing.map_or_else(Vec::new, |standing| standing.through_its_bar(timeline));
    for piece in (fresh.iter().flat_map(|part| &part.pieces)).chain(&unreached) {
        let run = &piece.run;
        if rows.get(run.price_bucket).is_none() {
            continue;
        }
        for span in timeline.slots_between(run.start_ms, run.end_ms) {
            let overlap = run
                .end_ms
                .min(span.end_ms)
                .saturating_sub(run.start_ms.max(span.start_ms));
            if overlap <= 0 {
                continue;
            }
            summary
                .entry((span.index, run.price_bucket, run.side))
                .or_insert_with(|| (SlotHeat::new(), span_ms(&span)))
                .0
                .add(piece, overlap);
        }
    }
    summary
        .into_iter()
        .filter_map(|((index, price_bucket, side), (heat, span_ms))| {
            let (y0, y1) = rows.get(price_bucket)?;
            let (x0, x1) = timeline.slot_bounds(index);
            let (generation, at_ms) = (heat.generation, heat.since_ms);
            let (quantity, peak) = heat.standing_quantity(span_ms);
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
            Some((index, draft))
        })
        .collect()
}

/// The summary bands of the slot at `index`, `x` left for the slot the bar
/// is drawn in: where it sits is the view's, read again at assembly.
fn slot_summary(fresh_summary: &[(usize, DraftCell)], index: usize) -> Vec<DraftCell> {
    let from = fresh_summary.partition_point(|(at, _)| *at < index);
    let to = fresh_summary.partition_point(|(at, _)| *at <= index);
    (fresh_summary[from..to].iter())
        .map(|(_, draft)| DraftCell {
            x0: 0.0,
            x1: 0.0,
            ..draft.clone()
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
    epoch: BlockEpoch,
) -> Vec<HeatBlock> {
    let mut cut: Vec<Vec<Piece>> = vec![Vec::new(); slots.len()];
    // A summary block keeps no piece: cut none.
    let pieces = if epoch.lane_form {
        &[][..]
    } else {
        &part.pieces[..]
    };
    for piece in pieces {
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
        .map(|(slot, pieces)| {
            let events_from = part
                .events
                .partition_point(|event| event.timestamp_ms < slot.start_ms);
            let events_to = part
                .events
                .partition_point(|event| event.timestamp_ms < slot.end_ms);
            HeatBlock {
                end_ms: slot.end_ms,
                summary: slot_summary(fresh_summary, slot.index),
                runs: Strongest::of(pieces, epoch.cells),
                events: part.events[events_from..events_to].to_vec(),
                held_from_ms: None,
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

/// The swept stretches' runs, joined across the edges where one stretch cut
/// them, in the sweep's order.
fn stitch(ask: &HeatAsk<'_>, fresh: &[Fresh], restarted: i64) -> Vec<VisualLiquidityRun> {
    let mut stretches: Vec<((i64, i64), &[Piece])> = fresh
        .iter()
        .map(|part| ((part.from_ms, part.to_ms), part.pieces.as_slice()))
        .collect();
    stretches.sort_by_key(|(span, _)| *span);
    let mut runs: Vec<VisualLiquidityRun> = Vec::new();
    // The runs ending where the next stretch begins, by level.
    let mut ending: BTreeMap<(u64, RestingSide, Decimal), usize> = BTreeMap::new();
    for ((from_ms, to_ms), pieces) in stretches {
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
            if run.end_ms >= to_ms {
                next.insert(key, index);
            }
        }
        ending = next;
    }
    runs.sort_unstable_by(sweep_order);
    runs
}

/// A run drawn where it happened.
pub(super) fn run_draft(
    run: &VisualLiquidityRun,
    (x0, x1): (f64, f64),
    (y0, y1): (f64, f64),
) -> DraftCell {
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
