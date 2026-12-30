//! The cursor's cell lookup: which pane's depth switch gates it, which cell wins, when the held
//! book is read and where a cell's edge falls.

use std::cell::Cell;
use std::sync::Arc;

use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::HeldHeat;
use quantick_orderflow::{
    DisplayGrouping, EffectiveGrouping, HeatmapCell, HeatmapConfig, HeatmapProjection, RestingSide,
};
use rust_decimal::Decimal;

use super::cell_hit::{CellProbe, flow_cell_at};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::viewport::Viewport;

/// One write to a config, a table row's change.
type Edit = fn(&mut HeatmapConfig);

const CHART: FlowRect = FlowRect {
    left: 0.0,
    top: 0.0,
    right: 1_000.0,
    bottom: 100.0,
};

/// A bid of `quantity` over `x0..x1` of the frame's normalized width: one candle slot, then
/// the lane.
fn cell(x0: f64, x1: f64, quantity: i64) -> HeatmapCell {
    HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::from(99),
        quantity: Decimal::from(quantity),
        x0,
        x1,
        y0: 0.4,
        y1: 0.6,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    }
}

fn projection(cells: Vec<HeatmapCell>) -> Arc<HeatmapProjection> {
    let mut projection = HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    );
    projection.cells = Arc::new(cells);
    projection.live_now_x = Some(1.0);
    Arc::new(projection)
}

/// A frame of one candle and the lane, a candle cell of 1 and a lane cell of 2.
fn frame() -> VisibleOrderflow {
    VisibleOrderflow::fixture(projection(vec![cell(0.0, 0.5, 1), cell(0.5, 1.0, 2)]), 2)
}

/// Capture on, both depth switches on, a 300 px lane.
fn config() -> HeatmapConfig {
    let mut config = HeatmapConfig {
        enabled: true,
        show_depth: true,
        ..Default::default()
    };
    config.live_lane.enabled = true;
    config.live_lane.show_depth = true;
    config
}

fn layout(viewport: &Viewport) -> ProjectedLayout<'_> {
    ProjectedLayout::new(CHART, viewport, 1, 0, 2, 300.0)
}

/// The centre of `cell` as the frame paints it.
fn centre(layout: ProjectedLayout<'_>, cell: &HeatmapCell) -> (f32, f32) {
    let rect = layout.heat_cell_rect(cell, 0.0, true);
    (
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    )
}

/// The quantity hit at `position`, the held book never asked.
fn hit_at(config: &HeatmapConfig, position: (f32, f32)) -> Option<Decimal> {
    let viewport = Viewport::new();
    let probe = CellProbe {
        layout: layout(&viewport),
        position,
        axis: None,
    };
    flow_cell_at(probe, config, &frame(), || None).map(|hit| hit.quantity)
}

#[test]
fn nothing_is_hit_outside_the_chart() {
    let viewport = Viewport::new();
    let (x, _) = centre(layout(&viewport), &cell(0.0, 0.5, 1));
    for (row, position) in [
        ("above", (x, -1.0)),
        ("below", (x, 101.0)),
        ("left", (-1.0, 50.0)),
    ] {
        assert_eq!(hit_at(&config(), position), None, "{row}");
    }
}

#[test]
fn a_hidden_depth_map_hides_its_cells_left_of_the_divider() {
    let viewport = Viewport::new();
    let position = centre(layout(&viewport), &cell(0.0, 0.5, 1));
    assert!(position.0 < 700.0, "a candle cell");
    assert_eq!(hit_at(&config(), position), Some(Decimal::ONE));
    let mut hidden = config();
    hidden.show_depth = false;
    assert_eq!(hit_at(&hidden, position), None);
}

#[test]
fn right_of_the_divider_the_lane_depth_switch_decides() {
    let viewport = Viewport::new();
    let position = centre(layout(&viewport), &cell(0.5, 1.0, 2));
    assert!(position.0 >= 700.0, "a lane cell");
    let rows: [(&str, Edit, Option<Decimal>); 3] = [
        ("both on", |_| {}, Some(Decimal::TWO)),
        ("candles off", |c| c.show_depth = false, Some(Decimal::TWO)),
        ("lane off", |c| c.live_lane.show_depth = false, None),
    ];
    for (row, edit, expected) in rows {
        let mut config = config();
        edit(&mut config);
        assert_eq!(hit_at(&config, position), expected, "{row}");
    }
}

#[test]
fn the_topmost_cell_wins_where_cells_overlap() {
    let viewport = Viewport::new();
    let mut frame = frame();
    frame.projection = projection(vec![cell(0.0, 0.5, 1), cell(0.0, 0.5, 3)]);
    let probe = CellProbe {
        layout: layout(&viewport),
        position: centre(layout(&viewport), &cell(0.0, 0.5, 1)),
        axis: None,
    };
    let hit = flow_cell_at(probe, &config(), &frame, || None).unwrap();
    assert_eq!(hit.quantity, Decimal::from(3), "the last painted is on top");
}

#[test]
fn the_held_book_is_read_only_in_the_lane_and_carries_its_end() {
    let viewport = Viewport::new();
    // The held book fills the lane alone: its whole width maps right of the divider.
    let held_cell = cell(0.0, 1.0, 7);
    let lane = centre(layout(&viewport), &cell(0.5, 1.0, 2));
    let candles = centre(layout(&viewport), &cell(0.0, 0.5, 1));
    let rows = [
        ("candles", candles, 0, Decimal::ONE, None),
        ("lane", lane, 1, Decimal::from(7), Some(5_000)),
    ];
    for (row, position, calls, quantity, end_ms) in rows {
        let asked = Cell::new(0);
        let probe = CellProbe {
            layout: layout(&viewport),
            position,
            axis: None,
        };
        let hit = flow_cell_at(probe, &config(), &frame(), || {
            asked.set(asked.get() + 1);
            let projection = projection(vec![held_cell.clone()]);
            Some((
                HeldHeat {
                    projection,
                    transform: quantick_orderflow::projection::MarketTransform::IDENTITY,
                    fading: None,
                },
                Some(5_000),
            ))
        })
        .unwrap();
        assert_eq!(asked.get(), calls, "{row}");
        assert_eq!(hit.quantity, quantity, "{row}");
        assert_eq!(hit.held_tape_end_ms, end_ms, "{row}");
    }

    let asked = Cell::new(0);
    let mut lane_off = config();
    lane_off.live_lane.show_depth = false;
    let probe = CellProbe {
        layout: layout(&viewport),
        position: lane,
        axis: None,
    };
    let hit = flow_cell_at(probe, &lane_off, &frame(), || {
        asked.set(asked.get() + 1);
        None
    });
    assert!(hit.is_none());
    assert_eq!(asked.get(), 0, "a closed gate never places the held book");
}

#[test]
fn a_cell_edge_is_inside() {
    let viewport = Viewport::new();
    let mut frame = frame();
    frame.projection = projection(vec![cell(0.0, 0.5, 1)]);
    let rect = layout(&viewport).heat_cell_rect(&cell(0.0, 0.5, 1), 0.0, true);
    let hit = |position| {
        let probe = CellProbe {
            layout: layout(&viewport),
            position,
            axis: None,
        };
        flow_cell_at(probe, &config(), &frame, || None).map(|hit| hit.quantity)
    };
    for (row, position, expected) in [
        (
            "top left",
            (rect.left.max(0.0), rect.top),
            Some(Decimal::ONE),
        ),
        (
            "bottom right",
            (rect.right, rect.bottom),
            Some(Decimal::ONE),
        ),
        ("just below", (rect.right, rect.bottom + 0.01), None),
        ("just right", (rect.right + 0.01, rect.bottom), None),
    ] {
        assert_eq!(hit(position), expected, "{row}");
    }
}

/// A frame placed on prices `100..200` and painted on an axis of `125..225`
/// is read where it was painted: the pointer and the paint agree while the
/// worker catches up with a vertical pan.
#[test]
fn the_pointer_reads_a_stale_row_on_the_axis_it_was_painted_on() {
    let viewport = Viewport::new();
    let mut frame = frame();
    let mut moved = (*frame.projection).clone();
    moved.price_window =
        quantick_orderflow::projection::PriceWindow::new(Decimal::from(100), Decimal::from(200));
    frame.projection = Arc::new(moved);
    let axis = Some((125.0, 225.0));
    let painted = centre(layout(&viewport).on_frame(&frame, axis), &cell(0.0, 0.5, 1));
    for (row, axis, expected) in [
        ("on the painted axis", axis, Some(Decimal::ONE)),
        ("where it was projected", None, None),
    ] {
        let probe = CellProbe {
            layout: layout(&viewport),
            position: painted,
            axis,
        };
        let hit = flow_cell_at(probe, &config(), &frame, || None);
        assert_eq!(hit.map(|hit| hit.quantity), expected, "{row}");
    }
}

/// With an inner gutter and a taller tape, a hit in the tape reads the tape's
/// full height (including below the trail's bottom), and the inner gutter hits nothing.
#[test]
fn tape_hit_uses_tape_height_and_inner_gutter_hits_nothing() {
    let viewport = Viewport::new();
    let mut split = layout(&viewport);
    split.inner_gutter_px = 60.0;
    split.tape_bottom = 200.0;
    let tape_cell = cell(0.5, 1.0, 2);
    // y0..y1 = 0.4..0.6 on 0..200 is y = 80..120; at y = 110 it is below CHART.bottom (100).
    let below_trail = (centre(split.on_tape_side(), &tape_cell).0, 110.0);
    let hit = flow_cell_at(
        CellProbe {
            layout: split,
            position: below_trail,
            axis: None,
        },
        &config(),
        &frame(),
        || None,
    );
    assert_eq!(hit.map(|h| h.quantity), Some(Decimal::from(2)));
    // Inside the trail's inner gutter (640..700): hits nothing.
    let miss = flow_cell_at(
        CellProbe {
            layout: split,
            position: (670.0, 50.0),
            axis: None,
        },
        &config(),
        &frame(),
        || None,
    );
    assert!(miss.is_none());
}
