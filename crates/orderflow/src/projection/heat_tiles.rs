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
use std::sync::Arc;

use super::{HeatmapCell, HeatmapProjection, SettledProjection};

/// One sealed bar's bands and the slot this frame draws the bar in.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatTile {
    /// Normalized `(left, right)` of the bar's slot in this frame.
    pub slot: (f64, f64),
    /// The bar's sealed stretch over its slot's: one, or above one for a
    /// slot that ends at the bar's last print (the last bar of a closed
    /// slice), whose cells past the slot's end are cut there.
    pub stretch: f64,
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
        placed(&self.tiles, &self.cells)
    }

    /// [`Self::heat_cells`] in the same order, but for the tiles no
    /// `slot_shown` and, in the others, the bands no `row_shown`: a frame
    /// holds screens of bars and of rows past the ones a painter shows, and
    /// placing a band copies it.
    pub fn shown_heat_cells<'a>(
        &'a self,
        slot_shown: impl Fn((f64, f64)) -> bool + 'a,
        row_shown: impl Fn((f64, f64)) -> bool + Copy + 'a,
    ) -> impl Iterator<Item = Cow<'a, HeatmapCell>> {
        (self.tiles.iter())
            .filter(move |tile| slot_shown(tile.slot))
            .flat_map(move |tile| {
                let rows = tile.cells.iter();
                rows.filter(move |cell| row_shown((cell.y0, cell.y1)))
                    .filter_map(move |cell| tile.place(cell).map(Cow::Owned))
            })
            .chain(self.cells.iter().map(Cow::Borrowed))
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
        placed(&self.tiles, &self.cells)
    }
}

fn placed<'a>(
    tiles: &'a [HeatTile],
    cells: &'a [HeatmapCell],
) -> impl DoubleEndedIterator<Item = Cow<'a, HeatmapCell>> {
    tiles
        .iter()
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
