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
use crate::projection::heat_cells::finish_capped;
use crate::projection::model::HeatmapCell;
use crate::timeline::SlotSpan;
use crate::{HeatProfile, VisualLiquidityRun};

/// Everything a tile's bands depend on besides its block, compared by value:
/// the cap, and every setting and scale step colour reads. A scale step added
/// at the newest end colours no sealed band; the oldest step, which colours
/// every band dated before it, is kept here, as is the pinned scale.
#[derive(Debug, Clone, PartialEq)]
struct TileKey {
    cap: usize,
    oldest_scale: Option<HeatScale>,
    intensity_mode: IntensityMode,
    gamma_bits: u32,
    heat_profile: HeatProfile,
    /// The cutoff a retention or a cap restarted every standing run at:
    /// what dates a band that stood since before it.
    restarted: i64,
    row_levels: u32,
    opacity_bits: u32,
    show_liquidity: bool,
}

#[derive(Debug)]
struct Tile {
    key: TileKey,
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
        let config = ask.history.config();
        let key = TileKey {
            cap: ask.tile_cap,
            oldest_scale: ask.history.heat_scale_at(i64::MIN),
            intensity_mode: config.intensity_mode.clone(),
            gamma_bits: config.gamma.to_bits(),
            heat_profile: config.heat_profile,
            restarted,
            row_levels: ask.key.row_levels,
            opacity_bits: config.opacity.to_bits(),
            show_liquidity: config.show_liquidity,
        };
        let open_ms = slot.start_ms;
        let tile = match self.0.get(&open_ms) {
            Some(tile) if tile.key == key => tile,
            _ => {
                let span = (block.end_ms - open_ms).max(1) as f64;
                let local = |time_ms: i64| (time_ms - open_ms) as f64 / span;
                let drafts = block
                    .pieces
                    .iter()
                    .filter_map(|Piece { run, .. }| {
                        let (y0, y1) = rows.get(run.price_bucket)?;
                        let (x0, x1) = (local(run.start_ms), local(run.end_ms));
                        let run = VisualLiquidityRun {
                            since_ms: run.since_ms.max(restarted),
                            ..run.clone()
                        };
                        (x1 > x0).then(|| run_draft(&run, x0, x1, y0, y1))
                    })
                    .collect();
                let (cells, dropped) = finish_capped(drafts, ask.key, config, key.cap);
                stats.tiles_built = stats.tiles_built.saturating_add(1);
                stats.cells_placed = stats.cells_placed.saturating_add(cells.len() as u64);
                self.0.entry(open_ms).insert_entry(Tile {
                    key,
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
            },
            tile.dropped,
        )
    }
}
