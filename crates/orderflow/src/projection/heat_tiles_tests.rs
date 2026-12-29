use std::borrow::Cow;
use std::cmp::Ordering;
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
        summary: false,
        cells: Arc::new(cells),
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

/// Beside a tape equal bands of neighbouring bars paint as one, and over
/// every bar the bands shown are its own, in its own order, a row or a bar
/// without a band included.
#[test]
fn joined_bands_paint_over_each_bar_what_its_tile_holds() {
    const BARS: usize = 12;
    const ROWS: usize = 9;
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    let mut projection = HeatmapProjection::empty(true, grouping);
    let slot = |bar: usize| (bar as f64 / 13.0, (bar + 1) as f64 / 13.0);
    let bands = |bar: usize| {
        let rows = (0..ROWS).filter(|row| bar != 5 && !(row + bar / 4).is_multiple_of(5));
        let band = |row: usize| HeatmapCell {
            // Up the prices, as a tile lists them.
            y0: (ROWS - 1 - row) as f64 / ROWS as f64,
            y1: (ROWS - row) as f64 / ROWS as f64,
            side: [RestingSide::Bid, RestingSide::Ask][usize::from(row > 4)],
            intensity: [0.2, 0.7][(bar / 3 + row) % 2],
            ..cell(0.0, 1.0)
        };
        // Both sides rest in the row the price is in.
        let ask = |row: usize| (row == 4).then_some((RestingSide::Ask, row));
        rows.flat_map(|row| [Some((band(row).side, row)), ask(row)])
            .flatten()
            .map(|(side, row)| HeatmapCell { side, ..band(row) })
            .collect()
    };
    projection.tiles = Arc::new(
        (0..BARS)
            .map(|bar| tile(slot(bar), 1.0, bands(bar)))
            .collect(),
    );
    // The rows at either end of the prices are off the pane.
    let row_side = |(y0, _): (f64, f64)| match y0 {
        y0 if y0 < 0.1 => Ordering::Less,
        y0 if y0 > 0.8 => Ordering::Greater,
        _ => Ordering::Equal,
    };
    let over = |bands: Vec<HeatmapCell>, bar: usize| {
        let (left, right) = slot(bar);
        let bands = bands.into_iter();
        let bands = bands.filter(|band| band.x0 <= left && band.x1 >= right);
        let seen = bands.map(|band| (band.y0.to_bits(), band.side, band.intensity));
        seen.collect::<Vec<_>>()
    };
    let each: Vec<_> = (projection.heat_cells().map(Cow::into_owned))
        .filter(|band| row_side((band.y0, band.y1)).is_eq())
        .collect();
    let shown = |projection: &HeatmapProjection| {
        let bands = projection.shown_heat_cells(|_| true, row_side);
        bands.map(Cow::into_owned).collect::<Vec<_>>()
    };
    // Tiles in no price order lose no band, a tape's marks on them or not.
    let mut shuffled = projection.clone();
    shuffled.live_now_x = Some(1.0);
    for tile in Arc::make_mut(&mut shuffled.tiles) {
        Arc::make_mut(&mut tile.cells).sort_by_key(|band| band.intensity.to_bits());
    }
    assert_eq!(shown(&shuffled).len(), each.len(), "bands in no order");
    for tile in Arc::make_mut(&mut projection.tiles) {
        tile.summary = true;
    }
    let joined = shown(&projection);
    assert!(joined.len() < each.len() / 2, "{} bands", joined.len());
    for bar in 0..BARS {
        assert_eq!(
            over(joined.clone(), bar),
            over(each.clone(), bar),
            "bar {bar}"
        );
    }
}
