use super::*;

/// The rows opened on a 100-wide axis at 1000..1100, grouped on 100.
fn opened() -> PriceRows {
    PriceRows::next(None, (1_000.0, 1_100.0))
}

/// The margin the worker reads is bounded: three spans past the axis in all,
/// whatever the price or the zoom.
#[test]
fn a_read_reaches_a_screen_and_a_half_past_each_edge_and_no_further() {
    assert_eq!(read_range((1_000.0, 1_100.0)), (850.0, 1_250.0));
    for visible in [(0.5, 0.75), (47_300.0, 47_400.0), (0.0, 4_096.0)] {
        let (low, high) = read_range(visible);
        assert!(low < visible.0 && visible.1 < high, "{visible:?}");
        assert_eq!(high - low, 4.0 * (visible.1 - visible.0), "{visible:?}");
    }
}

#[test]
fn rows_hold_while_the_axis_stays_well_inside_and_near_their_span() {
    let rows = opened();
    for (name, axis, held, regrouped) in [
        ("a pan a screen down", (900.0, 1_000.0), true, false),
        ("a pan a screen up", (1_100.0, 1_200.0), true, false),
        ("a pan near the edge", (870.0, 970.0), false, false),
        ("a pan past the edge", (700.0, 800.0), false, false),
        ("a zoom out to twice", (950.0, 1_150.0), true, false),
        ("the same from one edge", (1_000.0, 1_200.0), true, false),
        ("a zoom out past twice", (949.0, 1_151.0), false, true),
        ("a zoom in to half", (1_025.0, 1_075.0), true, false),
        ("a zoom in past half", (1_030.0, 1_070.0), false, true),
    ] {
        let next = PriceRows::next(Some(&rows), axis);
        assert_eq!(next == rows, held, "{name}: {next:?}");
        assert_eq!(next.span != rows.span, regrouped, "{name}: {next:?}");
        if !held {
            assert_eq!(next.window, read_range(axis), "{name} reads ahead again");
        }
    }
}

#[test]
fn the_history_budget_covers_every_screen_of_the_rows() {
    let config = HeatmapConfig::default();
    assert_eq!(
        history_config(&config).max_visible_cells,
        config.max_visible_cells * 4
    );
}
