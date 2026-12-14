use std::borrow::Cow;

use rust_decimal::Decimal;

use super::LaneShift;
use crate::projection::{GapPrimitive, HeatmapCell, HeatmapProjection};
use crate::{DisplayGrouping, EffectiveGrouping, LiveEdge, RestingSide};

/// A frame of two regions, a bar and the lane, whose lane was placed on
/// market time `0..6_000`.
fn placed() -> HeatmapProjection {
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    let mut projection = HeatmapProjection::empty(true, grouping);
    projection.lane_ms = Some((0, 6_000));
    projection
}

fn edge(now_ms: i64, window_ms: i64) -> Option<LiveEdge> {
    Some(LiveEdge {
        now_ms,
        window_ms,
        reference_ms: window_ms,
        on_newest_bar: true,
    })
}

/// The tape panned a quarter window on: its clock reads `1_500..7_500`.
fn panned() -> LaneShift {
    LaneShift::between(&placed(), edge(7_500, 6_000), 2).expect("the window moved")
}

fn cell(x0: f64, x1: f64, current_book: bool, lead_span: Option<(f64, f64)>) -> HeatmapCell {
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
        current_book,
        lead_span,
    }
}

#[test]
fn the_shift_maps_the_placed_window_onto_the_clock_affinely() {
    let rows = [
        ("panned on", edge(7_500, 6_000), [(0.0, -0.25), (1.0, 0.75)]),
        ("zoomed in", edge(6_000, 3_000), [(0.5, 0.0), (1.0, 1.0)]),
        ("zoomed out", edge(6_000, 12_000), [(0.0, 0.5), (1.0, 1.0)]),
    ];
    for (row, now, pairs) in rows {
        let shift = LaneShift::between(&placed(), now, 2).expect(row);
        for (from, to) in pairs {
            assert!((shift.fraction(from) - to).abs() < 1e-9, "{row}: {from}");
        }
    }
    let unplaced = HeatmapProjection {
        lane_ms: None,
        ..placed()
    };
    for (row, projection, now) in [
        ("the same window", placed(), edge(6_000, 6_000)),
        ("no clock", placed(), None),
        ("no recorded lane", unplaced, edge(7_500, 6_000)),
    ] {
        assert_eq!(LaneShift::between(&projection, now, 2), None, "{row}");
    }
}

#[test]
fn a_shifted_cell_stays_in_the_lane_or_leaves_it() {
    let shift = panned();
    let rows = [
        (
            "a bar's cell",
            cell(0.1, 0.4, false, None),
            Some((0.1, 0.4, None)),
        ),
        (
            "a run inside",
            cell(0.75, 1.0, false, None),
            Some((0.625, 0.875, None)),
        ),
        (
            "a run cut at the opening",
            cell(0.5, 0.75, false, None),
            Some((0.5, 0.625, None)),
        ),
        ("a run past the opening", cell(0.5, 0.6, false, None), None),
        (
            "the current book there",
            cell(0.5, 0.6, true, None),
            Some((0.5, 0.5, None)),
        ),
        (
            "a lead in the inset",
            cell(0.5, 0.5, false, Some((-0.5, 0.0))),
            Some((0.5, 0.5, Some((-0.75, -0.25)))),
        ),
    ];
    for (row, cell, expected) in rows {
        let shifted = shift
            .cell(&cell)
            .map(|cell| (cell.x0, cell.x1, cell.lead_span));
        assert_eq!(shifted, expected, "{row}");
    }
}

#[test]
fn a_reduction_or_gap_leaves_with_its_window() {
    let shift = panned();
    assert_eq!(shift.point(0.2), Some(0.2), "a bar's reduction stays");
    assert_eq!(shift.point(0.75), Some(0.625), "a lane reduction moves");
    assert_eq!(shift.point(0.55), None, "one past the opening is gone");
    let gap = |x0, x1| GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1,
        reason: crate::projection::BOOK_PENDING.to_owned(),
        lead_span: None,
    };
    let kept = gap(0.1, 0.3);
    assert!(
        matches!(shift.gap(Cow::Borrowed(&kept)), Some(Cow::Borrowed(_))),
        "untouched, uncopied"
    );
    let moved = shift
        .gap(Cow::Owned(gap(0.75, 1.0)))
        .map(|gap| (gap.x0, gap.x1));
    assert_eq!(moved, Some((0.625, 0.875)));
    assert!(
        shift.gap(Cow::Owned(gap(0.5, 0.6))).is_none(),
        "gone past the opening"
    );
}
