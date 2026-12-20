use std::borrow::Cow;
use std::sync::Arc;

use rust_decimal::Decimal;

use super::HeatTile;
use crate::projection::{HeatmapCell, HeatmapProjection, SettledProjection};
use crate::{DisplayGrouping, EffectiveGrouping, RestingSide};

fn cell(x0: f64, x1: f64) -> HeatmapCell {
    HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::ONE,
        quantity: Decimal::ONE,
        x0,
        x1,
        y0: 0.4,
        y1: 0.6,
        intensity: 1.0,
        alpha: 1.0,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    }
}

fn tile(slot: (f64, f64), stretch: f64, cells: Vec<HeatmapCell>) -> HeatTile {
    HeatTile {
        slot,
        stretch,
        cells: Arc::new(cells),
        bar_ms: (0, 1),
    }
}

#[test]
fn a_tile_places_its_bands_in_the_slot_and_cuts_them_at_its_end() {
    let rows = [
        ("whole bar", 1.0, (0.25, 0.75), Some((0.25, 0.35))),
        ("bar to its last print", 2.0, (0.25, 0.75), Some((0.3, 0.4))),
        (
            "band cut at the slot's end",
            2.0,
            (0.4, 0.9),
            Some((0.36, 0.4)),
        ),
        ("band past the slot's end", 2.0, (0.6, 0.9), None),
    ];
    for (row, stretch, (x0, x1), expected) in rows {
        let placed = tile((0.2, 0.4), stretch, Vec::new()).place(&cell(x0, x1));
        match (placed, expected) {
            (Some(placed), Some((left, right))) => {
                assert!((placed.x0 - left).abs() < 1e-12, "{row}: x0 {}", placed.x0);
                assert!((placed.x1 - right).abs() < 1e-12, "{row}: x1 {}", placed.x1);
                assert_eq!((placed.y0, placed.y1), (0.4, 0.6), "{row}: rows kept");
            }
            (None, None) => {}
            (placed, expected) => panic!("{row}: {placed:?} != {expected:?}"),
        }
    }
}

#[test]
fn a_frame_lists_its_tiles_in_slot_order_before_its_cells() {
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    let mut projection = HeatmapProjection::empty(true, grouping);
    projection.tiles = Arc::new(vec![
        tile((0.0, 0.5), 1.0, vec![cell(0.0, 1.0)]),
        tile((0.5, 1.0), 1.0, vec![cell(0.0, 0.5), cell(0.5, 1.0)]),
    ]);
    projection.cells = Arc::new(vec![cell(0.9, 1.0)]);
    let lefts: Vec<f64> = projection.heat_cells().map(|cell| cell.x0).collect();
    assert_eq!(lefts, [0.0, 0.5, 0.75, 0.9]);
    assert_eq!(projection.heat_cell_count(), 4);
    assert_eq!(
        projection.heat_cells().next_back().map(|cell| cell.x0),
        Some(0.9),
        "reversed, the topmost band comes first"
    );
}

impl SettledProjection {
    /// Its bands placed, each one a bar's edge cut joined again (the next
    /// piece of the same band starts where the last ended): the bands one
    /// sweep of the window draws, ordered by band, then left edge.
    pub(crate) fn bands(&self) -> Vec<HeatmapCell> {
        let band = |cell: &HeatmapCell| {
            (
                cell.generation,
                cell.side,
                cell.price_bucket,
                cell.quantity,
                cell.intensity.to_bits(),
                cell.alpha.to_bits(),
                cell.y0.to_bits(),
                cell.y1.to_bits(),
            )
        };
        let mut cells: Vec<HeatmapCell> = self.heat_cells().map(Cow::into_owned).collect();
        cells.sort_by(|a, b| band(a).cmp(&band(b)).then(a.x0.total_cmp(&b.x0)));
        let mut joined: Vec<HeatmapCell> = Vec::with_capacity(cells.len());
        for cell in cells {
            match joined.last_mut() {
                Some(last) if band(last) == band(&cell) && (last.x1 - cell.x0).abs() < 1e-9 => {
                    last.x1 = cell.x1;
                }
                _ => joined.push(cell),
            }
        }
        joined
    }
}
