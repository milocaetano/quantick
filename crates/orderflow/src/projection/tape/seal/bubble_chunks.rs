//! The native tape's cells, sealed in fixed market-time chunks: what the
//! live tape folded and a tape held in the past reads.
//!
//! Contract: market time is cut into chunks of [`bubble_chunk_ms`], aligned
//! to zero and to the native window, so no cell straddles two. A chunk is
//! sealed once a print past its end was recorded and nothing in it was
//! evicted: its cells are final but for a print that arrives late, which
//! folds it again. Its cells are kept under what they were folded on
//! ([`TapeKey`], the level's ticks) and the coverage of its span, without
//! depth evidence, so a chunk the live tape sealed ([`BubbleChunks::keep_live`])
//! is, cell for cell, the one a held tape would fold. A read folds only the
//! chunks it does not hold, a few a pass, nearest its anchor first, and the
//! chunk still open. A pane's zoom changes no cell. At most [`MAX_KEPT_CELLS`]
//! are kept, least recently read out first: the history's prints stay the
//! store. Owner: the engine's held tape
//! (`engine/past_tape.rs`), which lends it to the live pass.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rust_decimal::Decimal;

use crate::LiquidityHistory;
use crate::history::CoverageSegment;
use crate::interaction::AggressionCluster;
use crate::projection::constants::{BUBBLE_CHUNK_MS, LATE_PRINT_REACH_MS};
use crate::projection::tape_reuse::clipped;
use crate::projection::tape_seal::window_run;
use crate::projection::{NativeCells, TapeFacts, TapeKey, VolumeDots};
use crate::rebuild_cause::{TapeFold, TapeRefold};

/// The cells kept, about 45 MB an engine.
const MAX_KEPT_CELLS: usize = 150_000;

/// `span_ms` rounded up to whole `unit_ms`.
fn whole(span_ms: i64, unit_ms: i64) -> i64 {
    let unit_ms = unit_ms.max(1);
    (span_ms.max(1) + unit_ms - 1)
        .div_euclid(unit_ms)
        .saturating_mul(unit_ms)
}

/// The span of one chunk: [`BUBBLE_CHUNK_MS`], in whole native windows.
#[must_use]
pub fn bubble_chunk_ms(dot_window_ms: i64) -> i64 {
    whole(BUBBLE_CHUNK_MS, dot_window_ms)
}

/// `window_ms` in whole chunks.
#[must_use]
pub fn past_block_ms(window_ms: i64, dot_window_ms: i64) -> i64 {
    whole(window_ms, bubble_chunk_ms(dot_window_ms))
}

type Clip = Vec<(u64, i64, Option<i64>)>;

#[derive(Debug)]
struct Chunk {
    cells: Arc<[AggressionCluster]>,
    /// The coverage its prints were keyed on.
    coverage: Clip,
    /// The read that last used it.
    read: u64,
}

/// The sealed chunks folded on one key, by chunk start.
#[derive(Debug)]
struct Level {
    key: TapeKey,
    ticks: i64,
    chunks: BTreeMap<i64, Chunk>,
    /// Prints recorded when it was last read.
    recorded: u64,
    /// Chunks a print reached after they were sealed: folded from every
    /// print recorded since, however late.
    late: BTreeSet<i64>,
}

/// What a read of the chunks is folded from: the history, the dots and the
/// coverage its prints are keyed on.
#[derive(Clone, Copy)]
pub(in crate::projection) struct ChunkSource<'a> {
    pub(in crate::projection) history: &'a LiquidityHistory,
    pub(in crate::projection) dots: &'a VolumeDots,
    pub(in crate::projection) coverage: &'a [CoverageSegment],
}

impl ChunkSource<'_> {
    /// Whether nothing recorded from now on, but a late print, changes the
    /// chunk `[from_ms, until_ms)`.
    fn seals(self, from_ms: i64, until_ms: i64) -> bool {
        let printed = self.history.latest_print_ms();
        let evicted = self.history.evicted_through_ms();
        printed.is_some_and(|at| at >= until_ms) && evicted.is_none_or(|at| at < from_ms)
    }

    fn clip(self, from_ms: i64, until_ms: i64) -> Clip {
        clipped(self.coverage, (from_ms, until_ms)).collect()
    }
}

/// What one read did, in chunks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FoldPass {
    /// Sealed chunks this pass folded.
    pub(crate) folded: usize,
    /// Chunks left before the read is whole.
    pub(crate) pending: usize,
}

/// The native tape's sealed chunks.
#[derive(Debug)]
pub(crate) struct BubbleChunks {
    level: Option<Level>,
    reads: u64,
    folded: u64,
    max_cells: usize,
}

impl Default for BubbleChunks {
    fn default() -> Self {
        Self {
            level: None,
            reads: 0,
            folded: 0,
            max_cells: MAX_KEPT_CELLS,
        }
    }
}

impl BubbleChunks {
    /// Sealed chunks folded from prints, ever; those the live tape handed
    /// over cost none.
    #[cfg(test)]
    pub(crate) fn folded(&self) -> u64 {
        self.folded
    }

    /// Cells kept.
    pub(crate) fn kept_cells(&self) -> usize {
        let chunks = self.level.iter().flat_map(|level| level.chunks.values());
        chunks.map(|chunk| chunk.cells.len()).sum()
    }

    /// Open the level `source` folds on, without the chunks a print or the
    /// eviction reached since; why it starts empty, when another was kept.
    fn open_level(&mut self, source: ChunkSource<'_>) -> Option<TapeRefold> {
        let ChunkSource { history, dots, .. } = source;
        let window_ms = dots.tape_window_ms;
        let cause = match &self.level {
            None => Some(TapeRefold::Unsealed),
            Some(level) => (level.key.refold(history, window_ms))
                .or_else(|| (level.ticks != dots.tape_level_ticks).then_some(TapeRefold::Level)),
        };
        let recorded = history.counters().aggressions_recorded;
        let kept = self.level.take().filter(|_| cause.is_none());
        let mut level = kept.unwrap_or_else(|| Level {
            key: TapeKey::of(history, window_ms),
            ticks: dots.tape_level_ticks,
            chunks: BTreeMap::new(),
            recorded,
            late: BTreeSet::new(),
        });
        let retained = history.aggression_count();
        let fresh = (recorded.checked_sub(level.recorded))
            .and_then(|fresh| usize::try_from(fresh).ok())
            .filter(|fresh| *fresh <= retained);
        if let Some(fresh) = fresh {
            let chunk_ms = bubble_chunk_ms(window_ms);
            for print in history.aggressions().skip(retained - fresh) {
                let chunk = print.timestamp_ms.div_euclid(chunk_ms) * chunk_ms;
                if level.chunks.remove(&chunk).is_some() {
                    level.late.insert(chunk);
                }
            }
        } else {
            level.chunks.clear();
        }
        level.recorded = recorded;
        if let Some(horizon) = history.evicted_through_ms() {
            level.chunks.retain(|from_ms, _| *from_ms > horizon);
            level.late.retain(|from_ms| *from_ms > horizon);
        }
        self.level = Some(level);
        cause
    }

    /// Keep the chunks the live tape sealed in `facts`: a tape held there
    /// folds none of them again.
    pub(crate) fn keep_live(
        &mut self,
        history: &LiquidityHistory,
        dots: &VolumeDots,
        coverage: &[CoverageSegment],
        facts: &TapeFacts,
    ) {
        let source = ChunkSource {
            history,
            dots,
            coverage,
        };
        let window_ms = source.dots.tape_window_ms;
        let Some((seal, lane_from_ms)) =
            (facts.seal.as_ref()).and_then(|seal| Some((seal, seal.lane_from_ms?)))
        else {
            return;
        };
        let chunk_ms = bubble_chunk_ms(window_ms);
        let first = whole_chunk_from(lane_from_ms, chunk_ms);
        let until = seal.through_ms.div_euclid(chunk_ms) * chunk_ms;
        if first >= until || source.dots.tape_level_ticks != 1 {
            return;
        }
        self.open_level(source);
        self.reads += 1;
        let read = self.reads;
        let Some(level) = &mut self.level else {
            return;
        };
        for from_ms in (first..until).step_by(chunk_ms.unsigned_abs() as usize) {
            let until_ms = from_ms + chunk_ms;
            if let Some(chunk) = level.chunks.get_mut(&from_ms) {
                chunk.read = read;
                continue;
            }
            if !source.seals(from_ms, until_ms) {
                continue;
            }
            let run = window_run(facts, from_ms, until_ms, window_ms);
            let cells = facts.clusters.range(run).iter().map(without_evidence);
            let chunk = Chunk {
                cells: cells.collect(),
                coverage: source.clip(from_ms, until_ms),
                read,
            };
            level.chunks.insert(from_ms, chunk);
        }
        self.evict();
    }

    /// The cells of the whole chunks `[from_ms, until_ms)`, folding with
    /// `fold` (a span and how far its walk of the prints reaches) at most
    /// `pieces` sealed chunks not held, nearest `anchor_ms` first and
    /// those before it before those after; what is left is pending.
    pub(in crate::projection) fn read(
        &mut self,
        source: ChunkSource<'_>,
        (from_ms, until_ms): (i64, i64),
        anchor_ms: i64,
        pieces: usize,
        fold: impl Fn((i64, i64), Option<i64>) -> Vec<AggressionCluster>,
    ) -> (NativeCells, TapeFold, FoldPass) {
        let cause = self.open_level(source);
        self.reads += 1;
        let read = self.reads;
        let chunk_ms = bubble_chunk_ms(source.dots.tape_window_ms);
        let printed = source.history.latest_print_ms();
        let evicted = source.history.evicted_through_ms();
        let mut chunks = BTreeMap::new();
        let mut missing = Vec::new();
        let mut reused = false;
        let mut pass = FoldPass::default();
        let Some(level) = &mut self.level else {
            return (NativeCells::default(), TapeFold::Continued, pass);
        };
        for from_ms in (from_ms..until_ms).step_by(chunk_ms.unsigned_abs() as usize) {
            // Nothing was recorded past the newest print.
            if printed.is_none_or(|at| from_ms > at) {
                break;
            }
            let span = (from_ms, from_ms + chunk_ms);
            // Nothing is left of an evicted chunk.
            if evicted.is_some_and(|at| at >= span.1 - 1) {
                continue;
            }
            if !source.seals(span.0, span.1) {
                chunks.insert(from_ms, Arc::from(fold(span, Some(reach_of(span.1)))));
                continue;
            }
            match level.chunks.get_mut(&from_ms) {
                Some(chunk) if chunk.coverage == source.clip(span.0, span.1) => {
                    chunk.read = read;
                    reused = true;
                    chunks.insert(from_ms, Arc::clone(&chunk.cells));
                }
                _ => missing.push(from_ms),
            }
        }
        missing.sort_unstable_by_key(|from_ms| (*from_ms > anchor_ms, from_ms.abs_diff(anchor_ms)));
        pass.pending = missing.len().saturating_sub(pieces);
        missing.truncate(pieces);
        pass.folded = missing.len();
        self.folded += missing.len() as u64;
        for from_ms in missing {
            let until_ms = from_ms + chunk_ms;
            let reach = (!level.late.contains(&from_ms)).then(|| reach_of(until_ms));
            let cells: Arc<[_]> = Arc::from(fold((from_ms, until_ms), reach));
            chunks.insert(from_ms, Arc::clone(&cells));
            let chunk = Chunk {
                cells,
                coverage: source.clip(from_ms, until_ms),
                read,
            };
            level.chunks.insert(from_ms, chunk);
        }
        self.evict();
        let outcome = match cause {
            Some(cause) => TapeFold::Refolded(cause),
            None if !reused && pass.folded > 0 => TapeFold::Refolded(TapeRefold::Moved),
            None => TapeFold::Continued,
        };
        (NativeCells::of_chunks(chunks.into_values()), outcome, pass)
    }

    /// Drop the chunks least recently read until at most `max_cells` are
    /// kept; never one of the newest read.
    fn evict(&mut self) {
        let mut kept = self.kept_cells();
        let Some(level) = self.level.as_mut().filter(|_| kept > self.max_cells) else {
            return;
        };
        let mut ages: Vec<(u64, i64)> = (level.chunks.iter())
            .map(|(&from_ms, chunk)| (chunk.read, from_ms))
            .filter(|&(read, _)| read < self.reads)
            .collect();
        ages.sort_unstable();
        for (_, from_ms) in ages {
            if kept <= self.max_cells {
                break;
            }
            if let Some(chunk) = level.chunks.remove(&from_ms) {
                kept -= chunk.cells.len();
            }
        }
    }
}

/// How far the walk of the prints for a chunk ending at `until_ms` reaches.
fn reach_of(until_ms: i64) -> i64 {
    until_ms.saturating_add(LATE_PRINT_REACH_MS)
}

/// The first chunk starting at or after `from_ms`.
fn whole_chunk_from(from_ms: i64, chunk_ms: i64) -> i64 {
    from_ms
        .saturating_add(chunk_ms - 1)
        .div_euclid(chunk_ms)
        .saturating_mul(chunk_ms)
}

/// `cell` as folded from its prints alone.
fn without_evidence(cell: &AggressionCluster) -> AggressionCluster {
    AggressionCluster {
        matched_quantity: Decimal::ZERO,
        liquidity_event_ids: Vec::new(),
        ..cell.clone()
    }
}

#[cfg(test)]
#[path = "bubble_chunks_tests.rs"]
mod tests;
