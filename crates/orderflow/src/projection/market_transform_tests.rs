use rust_decimal::Decimal;

use super::MarketTransform;
use crate::projection::{HeatmapCell, HeatmapProjection, PriceWindow};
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
    Some(LiveEdge::new(now_ms, window_ms))
}

/// The tape panned a quarter window on: its clock reads `1_500..7_500`.
fn panned() -> MarketTransform {
    let shift = MarketTransform::on_clock(&placed(), edge(7_500, 6_000), 2);
    assert!(shift.moves_time(), "the window moved");
    shift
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
        let shift = MarketTransform::on_clock(&placed(), now, 2);
        assert!(shift.moves_time(), "{row}");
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
        assert_eq!(
            MarketTransform::on_clock(&projection, now, 2),
            MarketTransform::IDENTITY,
            "{row}"
        );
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
    let across = cell(0.5, 0.75, false, None);
    let beside = shift.cell_on(&across, true).unwrap();
    assert_eq!(
        (beside.x0, beside.x1, beside.lead_span),
        (0.5, 0.625, Some((-0.25, 0.25))),
        "a run across the opening reaches the inset beside it"
    );
}

/// A zoom-out opens a stretch the frame never read: what stood at the placed
/// opening covers it, a band carried and faint, a gap as the gap it is. A pan
/// on, a held book and a band inside the lane open none.
#[test]
fn a_zoom_out_carries_the_placed_opening_over_what_it_opened() {
    // 0..6_000 placed, -6_000..6_000 painted: the lane's left half is new.
    let out = MarketTransform::on_clock(&placed(), edge(6_000, 12_000), 2);
    let at_opening = cell(0.5, 0.75, false, None);
    let strip = out
        .before_opening(&at_opening, 0.0)
        .expect("a stretch opened");
    assert_eq!((strip.x0, strip.x1), (0.5, 0.75));
    assert_eq!(strip.lead_span, Some((f64::NEG_INFINITY, 0.5)));
    assert!(strip.carried);
    assert_eq!(strip.alpha, crate::projection::CARRIED_BOOK_ALPHA);
    let beside_lead = out.before_opening(&at_opening, -0.5).unwrap();
    assert_eq!(beside_lead.lead_span, Some((f64::NEG_INFINITY, 0.25)));
    let held = MarketTransform::held((0, 6_000), (6_000, 12_000), 2, (0.0, 1.0));
    for (row, shift, cell) in [
        ("inside the lane", out, cell(0.6, 0.75, false, None)),
        ("a pan on", panned(), at_opening.clone()),
        ("a held book", held, at_opening),
    ] {
        assert_eq!(shift.before_opening(&cell, 0.0), None, "{row}");
    }
    let gap = |x0: f64| crate::projection::GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1: 0.75,
        reason: crate::projection::BEFORE_CAPTURE.to_owned(),
        lead_span: None,
    };
    for (x0, moved) in [(0.5, 0.5), (0.6, 0.8)] {
        let gap = out.gap(std::borrow::Cow::Owned(gap(x0))).unwrap();
        assert!((gap.x0 - moved).abs() < 1e-9, "from {x0}: {}", gap.x0);
    }
}

#[test]
fn a_reduction_leaves_with_its_window() {
    let shift = panned();
    assert_eq!(shift.point(0.2), Some(0.2), "a bar's reduction stays");
    assert_eq!(shift.point(0.75), Some(0.625), "a lane reduction moves");
    assert_eq!(shift.point(0.55), None, "one past the opening is gone");
}

/// The forming bar's slot runs from its open to the live edge: what was
/// placed in it stretches with the clock, a reduction that leaves the lane
/// lands in it where a build at the new edge places it, and one at the
/// lane's new opening stays in the lane.
#[test]
fn a_reduction_in_the_forming_slot_stretches_with_the_clock() {
    let mut projection = placed();
    // The bar opened at -6_000; its slot ran to the edge, 6_000.
    projection.forming_ms = Some((-6_000, 6_000));
    let shift = MarketTransform::on_clock(&projection, edge(7_500, 6_000), 2);
    // Now the slot runs -6_000..7_500 and the lane 1_500..7_500.
    let rows = [
        (
            "placed at 0, the slot's middle",
            0.25,
            6_000.0 / 13_500.0 / 2.0,
        ),
        (
            "placed at 600 in the lane, left of it now",
            0.55,
            6_600.0 / 13_500.0 / 2.0,
        ),
        ("placed at 1_500, the lane's opening now", 0.625, 0.5),
        ("placed at 3_000, still in the lane", 0.75, 0.625),
    ];
    for (row, x, expected) in rows {
        let painted = shift.point(x).expect(row);
        assert!(
            (painted - expected).abs() < 1e-9,
            "{row}: {painted} != {expected}"
        );
    }
}

/// A stepped line keeps its run into the opening: the painter clips it, so
/// the best bid never piles onto the divider.
#[test]
fn a_line_vertex_moves_with_its_window_uncut() {
    let shift = panned();
    let rows = [
        ("a bar's vertex stays", 0.2, 0.2),
        ("a lane vertex moves", 0.75, 0.625),
        ("one past the opening runs on left of it", 0.5, 0.375),
    ];
    for (row, x, expected) in rows {
        assert!((shift.line_x(x) - expected).abs() < 1e-9, "{row}");
    }
}

/// A frame whose rows were placed on prices `100..200`.
fn priced() -> HeatmapProjection {
    let mut projection = placed();
    projection.price_window = PriceWindow::new(Decimal::from(100), Decimal::from(200));
    projection
}

/// Each pair is (normalized y on `100..200`, normalized y on the axis), so a
/// price keeps its place on the axis painted now.
#[test]
fn the_shift_maps_the_placed_prices_onto_the_axis_affinely() {
    let rows = [
        ("panned up", (150.0, 250.0), [(0.0, 0.5), (0.5, 1.0)]),
        ("zoomed in", (125.0, 175.0), [(0.25, 0.0), (0.5, 0.5)]),
        ("zoomed out", (0.0, 400.0), [(0.0, 0.5), (1.0, 0.75)]),
    ];
    for (row, axis, pairs) in rows {
        let shift = MarketTransform::IDENTITY.onto_axis(&priced(), axis);
        assert_ne!(shift, MarketTransform::IDENTITY, "{row}");
        for (from, to) in pairs {
            assert!((shift.y(from) - to).abs() < 1e-9, "{row}: {from}");
        }
    }
    let unplaced = HeatmapProjection {
        price_window: None,
        ..priced()
    };
    for (row, projection, axis) in [
        ("the same axis", priced(), (100.0, 200.0)),
        ("a degenerate axis", priced(), (150.0, 150.0)),
        ("an axis upside down", priced(), (200.0, 100.0)),
        ("a non-finite axis", priced(), (f64::NAN, 200.0)),
        ("no recorded window", unplaced, (150.0, 250.0)),
    ] {
        assert_eq!(
            MarketTransform::IDENTITY.onto_axis(&projection, axis),
            MarketTransform::IDENTITY,
            "{row}"
        );
    }
}
