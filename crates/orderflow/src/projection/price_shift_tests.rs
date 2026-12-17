use rust_decimal::Decimal;

use super::PriceShift;
use crate::projection::{HeatmapProjection, PriceWindow};
use crate::{DisplayGrouping, EffectiveGrouping};

/// A frame whose rows were placed on prices `100..200`.
fn placed() -> HeatmapProjection {
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    let mut projection = HeatmapProjection::empty(true, grouping);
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
        let shift = PriceShift::between(&placed(), axis).expect(row);
        for (from, to) in pairs {
            assert!((shift.y(from) - to).abs() < 1e-9, "{row}: {from}");
        }
    }
    let unplaced = HeatmapProjection {
        price_window: None,
        ..placed()
    };
    for (row, projection, axis) in [
        ("the same axis", placed(), (100.0, 200.0)),
        ("a degenerate axis", placed(), (150.0, 150.0)),
        ("an axis upside down", placed(), (200.0, 100.0)),
        ("a non-finite axis", placed(), (f64::NAN, 200.0)),
        ("no recorded window", unplaced, (150.0, 250.0)),
    ] {
        assert_eq!(PriceShift::between(&projection, axis), None, "{row}");
    }
}
