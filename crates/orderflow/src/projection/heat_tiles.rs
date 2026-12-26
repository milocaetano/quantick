//! A sealed bar's finished bands, placed once in the bar's own time and
//! moved into its slot by the painter.
//!
//! Contract: a [`HeatTile`]'s cells hold `x` as fractions of their bar's
//! sealed stretch (zero its open, one the next bar's open) and `y` on the
//! price rows the frame was built on; colour and the cell cap were applied
//! when the tile was built. A frame lists the tiles of the bars it shows with
//! the slot each is drawn in, so a drag along the bars shares every tile by
//! `Arc` and places no cell: [`HeatTile::place`] maps one at paint, and
//! [`HeatmapProjection::heat_cells`] lists a frame's bands, placed, in paint
//! order. Owner: the settled half's build (`heat_blocks`).
use std::borrow::Cow;
use std::cmp::{Ordering, Reverse};
use std::sync::Arc;

use super::{HeatmapCell, HeatmapProjection, SettledProjection};
use crate::history::RestingSide;

/// One sealed bar's bands and the slot this frame draws the bar in.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatTile {
    /// Normalized `(left, right)` of the bar's slot in this frame.
    pub slot: (f64, f64),
    /// The bar's sealed stretch over its slot's: one, or above one for a
    /// slot that ends at the bar's last print (the last bar of a closed
    /// slice), whose cells past the slot's end are cut there.
    pub stretch: f64,
    /// Whether [`Self::cells`] is a bar beside a tape: each band fills the
    /// bar, listed up the prices. Any other tile is in no such order.
    pub summary: bool,
    /// The bands, `x` in the bar's own fractions; shared by every frame
    /// that shows the bar.
    pub cells: Arc<Vec<HeatmapCell>>,
}

impl HeatTile {
    /// `cell` in the slot this frame draws its bar in; `None` once the slot's
    /// end cut it to nothing.
    #[must_use]
    pub fn place(&self, cell: &HeatmapCell) -> Option<HeatmapCell> {
        let (left, right) = self.slot;
        let width = right - left;
        let (from, to) = (
            (cell.x0 * self.stretch).min(1.0),
            (cell.x1 * self.stretch).min(1.0),
        );
        (to > from).then(|| HeatmapCell {
            x0: left + width * from,
            x1: left + width * to,
            ..cell.clone()
        })
    }
}

impl HeatmapProjection {
    /// Every band this frame draws, placed: the sealed bars' tiles in slot
    /// order, then [`Self::cells`]. Reversed, the topmost band first.
    pub fn heat_cells(&self) -> impl DoubleEndedIterator<Item = Cow<'_, HeatmapCell>> {
        placed(self.tiles.iter(), &self.cells)
    }

    /// [`Self::heat_cells`] but for the tiles no `slot_shown`: placing a band
    /// copies it, and a frame holds many more than a point of it asks for.
    pub fn heat_cells_of(
        &self,
        slot_shown: impl Fn((f64, f64)) -> bool,
    ) -> impl DoubleEndedIterator<Item = Cow<'_, HeatmapCell>> {
        let tiles = self.tiles.iter().filter(move |tile| slot_shown(tile.slot));
        placed(tiles, &self.cells)
    }

    /// What paints as [`Self::heat_cells`] does where the painter looks: the
    /// tiles no `slot_shown` are left out, and in the others the rows
    /// `row_side` does not place on the pane (`Equal`; past one edge `Less`,
    /// past the other `Greater`). Of [`HeatTile::summary`] tiles equal bands
    /// of neighbouring bars come as one, a row after the other: over any bar
    /// the bands keep their order.
    pub fn shown_heat_cells(
        &self,
        slot_shown: impl Fn((f64, f64)) -> bool,
        row_side: impl Fn((f64, f64)) -> Ordering,
    ) -> impl Iterator<Item = Cow<'_, HeatmapCell>> {
        let shown = || self.tiles.iter().filter(|tile| slot_shown(tile.slot));
        let side = |cell: &HeatmapCell| row_side((cell.y0, cell.y1));
        let bands = if shown().all(|tile| tile.summary) {
            joined(shown(), side)
        } else {
            let mut bands = Vec::new();
            for tile in shown() {
                let rows = tile.cells.iter().filter(|cell| side(cell).is_eq());
                bands.extend(rows.filter_map(|cell| tile.place(cell)));
            }
            bands
        };
        (bands.into_iter().map(Cow::Owned)).chain(self.cells.iter().map(Cow::Borrowed))
    }

    /// How many bands [`Self::heat_cells`] can list, before a slot's end cuts
    /// any: what the frame holds.
    #[must_use]
    pub fn heat_cell_count(&self) -> usize {
        self.cells.len()
            + self
                .tiles
                .iter()
                .map(|tile| tile.cells.len())
                .sum::<usize>()
    }
}

impl SettledProjection {
    /// [`HeatmapProjection::heat_cells`] of this half.
    pub fn heat_cells(&self) -> impl DoubleEndedIterator<Item = Cow<'_, HeatmapCell>> {
        placed(self.tiles.iter(), &self.cells)
    }
}

/// One price row of [`joined`]: its bands so far, the newest last.
struct Row {
    at: RowKey,
    runs: Vec<HeatmapCell>,
}

/// A row's place in a tile: up the prices, then by side.
type RowKey = (Reverse<u64>, RestingSide);

/// The bands of `tiles`, all [`HeatTile::summary`], on the rows `side` places
/// on the pane: a row after the other, a band held through neighbouring bars
/// at one strength as one.
fn joined<'a>(
    tiles: impl Iterator<Item = &'a HeatTile>,
    side: impl Fn(&HeatmapCell) -> Ordering,
) -> Vec<HeatmapCell> {
    let mut rows: Vec<Row> = Vec::new();
    for tile in tiles {
        let mut cells = tile.cells.as_slice();
        // The rows past an edge come together: found, never walked.
        if let Some(edge) = cells.first().map(&side).filter(|edge| edge.is_ne()) {
            cells = &cells[cells.partition_point(|cell| side(cell) == edge)..];
        }
        cells = &cells[..cells.partition_point(|cell| side(cell).is_eq())];
        // Both lists climb the same prices, so one walk pairs them.
        let mut next = 0;
        for cell in cells {
            let at = (Reverse(cell.y0.to_bits()), cell.side);
            next += rows[next..].iter().take_while(|row| row.at < at).count();
            if rows.get(next).is_none_or(|row| row.at != at) {
                let runs = Vec::new();
                rows.insert(next, Row { at, runs });
            }
            let runs = &mut rows[next].runs;
            let paint = |band: &HeatmapCell| (band.y1, band.intensity, band.alpha);
            match runs.last_mut() {
                Some(run) if run.x1 == tile.slot.0 && paint(run) == paint(cell) => {
                    run.x1 = tile.slot.1;
                }
                _ => runs.push(HeatmapCell {
                    x0: tile.slot.0,
                    x1: tile.slot.1,
                    ..cell.clone()
                }),
            }
        }
    }
    rows.into_iter().flat_map(|row| row.runs).collect()
}

fn placed<'a>(
    tiles: impl DoubleEndedIterator<Item = &'a HeatTile>,
    cells: &'a [HeatmapCell],
) -> impl DoubleEndedIterator<Item = Cow<'a, HeatmapCell>> {
    tiles
        .flat_map(|tile| {
            tile.cells
                .iter()
                .filter_map(move |cell| tile.place(cell).map(Cow::Owned))
        })
        .chain(cells.iter().map(Cow::Borrowed))
}

#[cfg(test)]
#[path = "heat_tiles_tests.rs"]
mod tests;
