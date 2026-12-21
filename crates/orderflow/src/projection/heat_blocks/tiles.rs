//! Each sealed bar's bands, coloured and capped once in the bar's own time.
//!
//! Contract: a tile is built from its bar's [`HeatBlock`] and kept while the
//! block stands and its [`TileKey`] holds, so a drag along the bars reuses
//! it whole. Its cap is the window's divided by the bars the window shows:
//! a drag keeps that count, so the same bands survive every step, and the
//! window still never draws more than its cap. Its colour reads the scale
//! in force when each band began, which no later book changes.
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{HeatAsk, HeatBlock, HeatBlockStats, HeatTile, Piece, PriceRows, run_draft};
use crate::config::IntensityMode;
use crate::history::HeatScale;
use crate::projection::heat_cells::{DraftCell, finish_capped};
use crate::projection::model::HeatmapCell;
use crate::timeline::SlotSpan;
use crate::{HeatProfile, VisualLiquidityRun};

/// Everything a tile's bands depend on besides its block, compared by value:
/// the cap, and every setting colour reads. A scale step is recorded at a
/// book stamp, and a block is sealed short of the newest book, so a step
/// added later dates after every band a tile holds; a prune keeps the step
/// in force at its cutoff, which dates any band from before it.
/// Only the first measurement colours what read the presence band before.
#[derive(Debug, Clone, PartialEq)]
struct TileKey {
    cap: usize,
    measured: bool,
    intensity_mode: IntensityMode,
    gamma_bits: u32,
    heat_profile: HeatProfile,
    row_levels: u32,
    opacity_bits: u32,
    show_liquidity: bool,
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
}

/// The tiles of the blocks [`super::HeatBlocks`] keeps, by bar open.
#[derive(Debug, Default)]
pub(super) struct Tiles(BTreeMap<i64, Tile>);

impl Tiles {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// Forget the tile of the bar opening at `open_ms`: its block is new.
    pub(super) fn forget(&mut self, open_ms: i64) {
        self.0.remove(&open_ms);
    }

    /// Keep only the tiles whose block is still kept.
    pub(super) fn keep_blocks(&mut self, blocks: &BTreeMap<i64, Arc<HeatBlock>>) {
        self.0.retain(|open_ms, _| blocks.contains_key(open_ms));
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
            (block.pieces.iter())
                .map(|piece| piece.run.since_ms)
                .min()
                .unwrap_or(i64::MAX)
        };
        let drafts = || {
            let span = (block.end_ms - open_ms).max(1) as f64;
            let local = |time_ms: i64| (time_ms - open_ms) as f64 / span;
            let mut drafts = Vec::with_capacity(block.pieces.len());
            drafts.extend(block.pieces.iter().filter_map(|Piece { run, .. }| {
                let (y0, y1) = rows.get(run.price_bucket)?;
                let (x0, x1) = (local(run.start_ms), local(run.end_ms));
                let run = VisualLiquidityRun {
                    since_ms: run.since_ms.max(restarted),
                    ..run.clone()
                };
                (x1 > x0).then(|| run_draft(&run, x0, x1, y0, y1))
            }));
            drafts
        };
        self.cached(
            (slot, block),
            ask,
            restarted,
            stats,
            (oldest_since_ms, drafts),
        )
    }

    /// The tile of `block`'s summary bands, a tape on screen: each fills the
    /// bar's slot, so it is built once and kept as the bar's runs are.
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
        let drafts = || {
            (block.summary.iter())
                .map(|draft| DraftCell {
                    x0: 0.0,
                    x1: 1.0,
                    at_ms: draft.at_ms.max(restarted),
                    ..draft.clone()
                })
                .collect()
        };
        self.cached(
            (slot, block),
            ask,
            restarted,
            stats,
            (oldest_since_ms, drafts),
        )
    }

    /// The tile kept for `slot` when it still fits `ask`, else one built from
    /// `drafts`, placed in the bar's own time; and the bands its cap left out.
    fn cached(
        &mut self,
        (slot, block): (&SlotSpan, &HeatBlock),
        ask: &HeatAsk<'_>,
        restarted: i64,
        stats: &mut HeatBlockStats,
        (oldest_since_ms, drafts): (impl FnOnce() -> i64, impl FnOnce() -> Vec<DraftCell>),
    ) -> (HeatTile, usize) {
        let config = ask.history.config();
        let key = TileKey {
            cap: ask.tile_cap,
            measured: ask.history.heat_scale_at(i64::MIN).is_some(),
            intensity_mode: config.intensity_mode.clone(),
            gamma_bits: config.gamma.to_bits(),
            heat_profile: config.heat_profile,
            row_levels: ask.key.row_levels,
            opacity_bits: config.opacity.to_bits(),
            show_liquidity: config.show_liquidity,
        };
        let open_ms = slot.start_ms;
        let restart = |oldest_since_ms: i64| {
            (restarted > oldest_since_ms).then(|| ask.history.heat_scale_at(restarted))
        };
        let tile = match self.0.get(&open_ms) {
            Some(tile) if tile.key == key && tile.restarted == restart(tile.oldest_since_ms) => {
                tile
            }
            _ => {
                let oldest_since_ms = oldest_since_ms();
                let (cells, dropped) = finish_capped(drafts(), ask.key, config, key.cap);
                stats.tiles_built = stats.tiles_built.saturating_add(1);
                stats.cells_placed = stats.cells_placed.saturating_add(cells.len() as u64);
                self.0.entry(open_ms).insert_entry(Tile {
                    key,
                    oldest_since_ms,
                    restarted: restart(oldest_since_ms),
                    cells: Arc::new(cells),
                    dropped,
                });
                &self.0[&open_ms]
            }
        };
        let stretch = (block.end_ms - open_ms) as f64 / (slot.end_ms - open_ms).max(1) as f64;
        (
            HeatTile {
                slot: ask.timeline.slot_bounds(slot.index),
                stretch,
                cells: Arc::clone(&tile.cells),
                bar_ms: (open_ms, block.end_ms),
            },
            tile.dropped,
        )
    }
}
