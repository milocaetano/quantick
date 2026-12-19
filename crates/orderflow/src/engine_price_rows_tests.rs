use super::*;

/// The rows opened on a 100-wide axis at 1000..1100: 900..1200, grouped on 100.
fn opened() -> PriceRows {
    PriceRows::next(None, (1_000.0, 1_100.0))
}

#[test]
fn rows_hold_while_the_axis_stays_inside_and_near_their_span() {
    let rows = opened();
    assert_eq!(rows.window, (900.0, 1_200.0));
    for (name, axis, held) in [
        ("a pan a screen down", (900.0, 1_000.0), true),
        ("a pan a screen up", (1_100.0, 1_200.0), true),
        ("a pan past the padding", (899.0, 999.0), false),
        ("a zoom out to twice the span", (950.0, 1_150.0), true),
        ("a zoom in to half the span", (1_025.0, 1_075.0), true),
        ("a zoom in past half the span", (1_030.0, 1_070.0), false),
    ] {
        let next = PriceRows::next(Some(&rows), axis);
        assert_eq!(next == rows, held, "{name}: {next:?}");
        if !held {
            assert_eq!(next, PriceRows::next(None, axis), "{name} opens fresh rows");
        }
    }
}

#[test]
fn the_history_budget_covers_every_screen_of_the_rows() {
    let config = HeatmapConfig::default();
    assert_eq!(
        history_config(&config).max_visible_cells,
        config.max_visible_cells * 3
    );
}
