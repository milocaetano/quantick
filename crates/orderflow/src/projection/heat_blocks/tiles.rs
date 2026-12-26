//! Each sealed bar's bands, coloured and capped once in the bar's own time.
//!
//! Contract: a tile is built from its bar's [`HeatBlock`] and kept while the
//! block stands and its [`TileKey`] holds, so a drag along the bars reuses
//! it whole. Without a tape its cap is the window's divided by the bars the
//! window shows: a drag keeps that count, so the same bands survive every
//! step, and the window still never draws more than its cap. Beside a tape a
//! bar keeps every row ([`Tiles::summary_tile`]). Its colour reads the scale
//! in force when each band began, which no later book changes.
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{BarKey, HeatAsk, HeatBlock, HeatBlockStats, HeatTile, PriceRows, run_draft};
use crate::cache_epoch::CacheEpoch;
use crate::history::HeatScale;
use crate::projection::heat_cells::{DraftCell, finish_capped, strongest_first};
use crate::projection::model::HeatmapCell;
use crate::timeline::SlotSpan;
use crate::{LiquidityHistory, VisualLiquidityRun};

/// Everything a sealed span's colours read besides its bands, compared by
/// value: the epoch of every setting colour reads (row levels too, read off
/// the settings and the span's grouping), and whether any book was measured.
/// A scale step is recorded at a book stamp, and a span is sealed short of
/// the newest book, so a step added later dates after every band it holds;
/// a prune keeps the step in force at its cutoff, which dates any band from
/// before it. Only the first measurement colours what read the presence
/// band before. Shared by a sealed bar's tile and a sealed lane chunk's
/// (`lane_heat::chunk_tiles`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::projection) struct ColourKey {
    measured: bool,
    /// A heat profile left and taken again leaves equal settings on new
    /// scales.
    restarts: u64,
    epoch: CacheEpoch,
}

impl ColourKey {
    pub(in crate::projection) fn of(history: &LiquidityHistory, epoch: CacheEpoch) -> Self {
        Self {
            measured: history.heat_scale_at(i64::MIN).is_some(),
            restarts: history.heat_scale_restarts(),
            epoch,
        }
    }
}

/// The scale in force at `restarted`, the cutoff a retention or a cap
/// restarted every standing run at, when it dates a band of a span whose
/// oldest band last changed at `oldest_since_ms`: a span keeps its colours
/// while this stays what it was when the span was built.
fn restart_scale(
    history: &LiquidityHistory,
    restarted: i64,
    oldest_since_ms: i64,
) -> Option<Option<HeatScale>> {
    (restarted > oldest_since_ms).then(|| history.heat_scale_at(restarted))
}

/// Everything a tile's bands depend on besides its block: the cap (beside a
/// tape, how many rows merge) and what its colours read.
#[derive(Debug, Clone, PartialEq)]
struct TileKey {
    cap: usize,
    colour: ColourKey,
}

#[derive(Debug)]
struct Tile {
    key: TileKey,
    /// When the bar's oldest band last changed size.
    oldest_since_ms: i64,
    /// The scale in force at the cutoff a retention or a cap restarted every
    /// standing run at, when it dates one of the bar's bands (one that stood
    /// since before it): the cutoff moves with every eviction, its scale
    /// only at a scale step, and most bars hold no band that old.
    restarted: Option<Option<HeatScale>>,
    cells: Arc<Vec<HeatmapCell>>,
    dropped: usize,
    /// The block's strongest runs, once a cap ranked them: a smaller cap, or
    /// one a zoom or two larger, takes its bands from them.
    ranked: Option<Arc<Ranked>>,
}

/// How many times a cap's bands are ranked for the caps after it.
const RANKED_CAPS: usize = 4;

/// The strongest drawable runs of a block, strongest first, as positions in
/// [`HeatBlock::runs`], of `drawable`.
#[derive(Debug)]
struct Ranked {
    first: Vec<usize>,
    drawable: usize,
}

/// The tiles of the blocks [`super::HeatBlocks`] keeps, by bar span.
#[derive(Debug, Default)]
pub(super) struct Tiles(BTreeMap<BarKey, Tile>);

impl Tiles {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// Forget the tile of the bar over `span`: its block is new.
    pub(super) fn forget(&mut self, span: BarKey) {
        self.0.remove(&span);
    }

    /// Keep only the tiles whose block is still kept.
    pub(super) fn keep_blocks(&mut self, blocks: &BTreeMap<BarKey, Arc<HeatBlock>>) {
        self.0.retain(|span, _| blocks.contains_key(span));
    }

    /// The tile of `block`, drawn in `slot`, built if none fits `ask`, and
    /// the bands its cap left out.
    pub(super) fn tile(
        &mut self,
        slot: &SlotSpan,
        block: &HeatBlock,
        ask: &HeatAsk<'_>,
        restarted: i64,
        rows: &mut PriceRows,
        stats: &mut HeatBlockStats,
    ) -> (HeatTile, usize) {
        let open_ms = slot.start_ms;
        let oldest_since_ms = || {
            (block.runs.pieces.iter())
                .map(|piece| piece.run.since_ms)
                .min()
                .unwrap_or(i64::MAX)
        };
        let pieces = &block.runs.pieces;
        let bands = |ranked: Option<Arc<Ranked>>| {
            let span = (block.end_ms - open_ms).max(1) as f64;
            let local = |time_ms: i64| (time_ms - open_ms) as f64 / span;
            let mut draft = |at: usize| {
                let run = &pieces[at].run;
                let (y0, y1) = rows.get(run.price_bucket)?;
                let (x0, x1) = (local(run.start_ms), local(run.end_ms));
                let run = VisualLiquidityRun {
                    since_ms: run.since_ms.max(restarted),
                    ..run.clone()
                };
                (x1 > x0).then(|| (at, run_draft(&run, (x0, x1), (y0, y1))))
            };
            let (config, cap) = (ask.history.config(), ask.tile_cap);
            let serves = |ranked: &Arc<Ranked>| {
                config.show_liquidity && cap <= ranked.first.len() && cap < ranked.drawable
            };
            let ranked = match ranked.filter(serves) {
                Some(ranked) => ranked,
                None => {
                    let (at, drafts): (Vec<usize>, Vec<DraftCell>) =
                        (0..pieces.len()).filter_map(&mut draft).unzip();
                    if !config.show_liquidity || drafts.len() <= cap {
                        let (cells, dropped) = finish_capped(drafts, ask.key, config, cap);
                        return (cells, dropped, None);
                    }
                    let first = strongest_first(&drafts, cap.saturating_mul(RANKED_CAPS));
                    Arc::new(Ranked {
                        first: first.into_iter().map(|rank| at[rank]).collect(),
                        drawable: drafts.len(),
                    })
                }
            };
            let kept = ranked.first[..cap].iter().filter_map(|&at| draft(at));
            let (cells, _) =
                finish_capped(kept.map(|(_, band)| band).collect(), ask.key, config, cap);
            (cells, ranked.drawable - cap, Some(ranked))
        };
        self.cached(
            (slot, block, ask.tile_cap),
            ask,
            restarted,
            stats,
            (oldest_since_ms, bands),
        )
    }

    /// The tile of `block`'s summary bands, a tape on screen: each fills the
    /// bar's slot, so it is built once and kept as the bar's runs are. A
    /// share of the window's cap would empty rows the bar drew while it
    /// formed, a blink at every close: it draws them
    /// all, on the rows the forming bar is drawn on ([`HeatAsk::coarse`]).
    pub(super) fn summary_tile(
        &mut self,
        slot: &SlotSpan,
        block: &HeatBlock,
        ask: &HeatAsk<'_>,
        restarted: i64,
        stats: &mut HeatBlockStats,
    ) -> (HeatTile, usize) {
        let oldest_since_ms = || {
            (block.summary.iter())
                .map(|draft| draft.at_ms)
                .min()
                .unwrap_or(i64::MAX)
        };
        let bands = |_: Option<Arc<Ranked>>| {
            let drafts = (block.summary.iter())
                .map(|draft| DraftCell {
                    x0: 0.0,
                    x1: 1.0,
                    at_ms: draft.at_ms.max(restarted),
                    ..draft.clone()
                })
                .collect();
            let config = ask.history.config();
            let rows = ask.coarse.merge(drafts);
            let (cells, dropped) = finish_capped(rows, ask.key, config, usize::MAX);
            (cells, dropped, None)
        };
        let (tile, dropped) = self.cached(
            (slot, block, ask.coarse.merged() as usize),
            ask,
            restarted,
            stats,
            (oldest_since_ms, bands),
        );
        let summary = true;
        (HeatTile { summary, ..tile }, dropped)
    }

    /// The tile kept for `slot` when it still fits `ask`, else one of `bands`,
    /// placed in the bar's own time; and the bands its cap left out.
    fn cached(
        &mut self,
        (slot, block, cap): (&SlotSpan, &HeatBlock, usize),
        ask: &HeatAsk<'_>,
        restarted: i64,
        stats: &mut HeatBlockStats,
        (oldest_since_ms, bands): (
            impl FnOnce() -> i64,
            impl FnOnce(Option<Arc<Ranked>>) -> (Vec<HeatmapCell>, usize, Option<Arc<Ranked>>),
        ),
    ) -> (HeatTile, usize) {
        let key = TileKey {
            cap,
            colour: ColourKey::of(ask.history, ask.epoch),
        };
        let open_ms = slot.start_ms;
        let span = (open_ms, block.end_ms);
        let restart = |oldest_since_ms: i64| restart_scale(ask.history, restarted, oldest_since_ms);
        let tile = match self.0.get(&span) {
            Some(tile) if tile.key == key && tile.restarted == restart(tile.oldest_since_ms) => {
                tile
            }
            _ => {
                let oldest_since_ms = oldest_since_ms();
                let ranked = self.0.get(&span).and_then(|tile| tile.ranked.clone());
                let (cells, dropped, ranked) = bands(ranked);
                stats.tiles_built = stats.tiles_built.saturating_add(1);
                stats.cells_placed = stats.cells_placed.saturating_add(cells.len() as u64);
                self.0.entry(span).insert_entry(Tile {
                    key,
                    oldest_since_ms,
                    restarted: restart(oldest_since_ms),
                    cells: Arc::new(cells),
                    dropped,
                    ranked,
                });
                &self.0[&span]
            }
        };
        let stretch = (block.end_ms - open_ms) as f64 / (slot.end_ms - open_ms).max(1) as f64;
        (
            HeatTile {
                slot: ask.timeline.slot_bounds(slot.index),
                stretch,
                summary: false,
                cells: Arc::clone(&tile.cells),
            },
            tile.dropped,
        )
    }
}
