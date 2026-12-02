//! A row and a column carved as spans, moved here from the app's egui
//! carve, which only turns these spans into rectangles.

use super::*;
use crate::canvas_layout::{
    COLLAPSE_AT_PX, COLLAPSED_HIT_PX, COLLAPSED_PANE_WIDTH_PX, MIN_PANE_WIDTH_PX,
};

/// The canvas the row tests carve: 1000 px from the left edge.
const CANVAS: Span = (0.0, 1000.0);

fn extent((from, to): Span) -> f32 {
    to - from
}

/// The row as the app carves it: the plain split, no rails met.
fn split_row(area: Span, widths: &[PaneWidth]) -> Split {
    split(area.0, extent(area), widths)
}

/// The column as the app carves it: open panes meet a folded one's rail.
fn split_column(area: Span, heights: &[PaneWidth]) -> Split {
    split(area.0, extent(area), heights).meeting_rails(heights)
}

/// The row spends the canvas exactly once, whatever it holds. A sliver of
/// unpainted canvas between two panes reads as a rendering fault.
fn assert_spends_the_canvas(area: Span, areas: &Split) {
    let spent: f32 = areas.panes().iter().map(|pane| extent(*pane)).sum::<f32>()
        + areas
            .dividers()
            .iter()
            .map(|divider| extent(*divider))
            .sum::<f32>();
    assert!(
        (spent - extent(area)).abs() < 1e-3,
        "the row spent {spent} of a {} canvas",
        extent(area)
    );
    assert_eq!(areas.panes().first().map(|pane| pane.0), Some(area.0));
    assert_eq!(areas.panes().last().map(|pane| pane.1), Some(area.1));
}

#[test]
fn a_lone_pane_takes_the_whole_canvas_and_needs_no_divider() {
    let area = CANVAS;
    let areas = split_row(area, &[PaneWidth::Auto]);
    assert_eq!(areas.panes(), &[area]);
    assert!(areas.dividers().is_empty(), "one pane has no seam");
}

#[test]
fn there_is_always_one_fewer_divider_than_pane() {
    for count in 1..=MAX_CANVAS_PANES {
        let widths = vec![PaneWidth::Auto; count];
        let areas = split_row(CANVAS, &widths);
        assert_eq!(areas.panes().len(), count);
        assert_eq!(
            areas.dividers().len(),
            count - 1,
            "{count} panes must have {} seams",
            count - 1
        );
    }
}

#[test]
fn every_pane_count_spends_the_canvas_exactly_once() {
    for count in 1..=MAX_CANVAS_PANES {
        let widths = vec![PaneWidth::Auto; count];
        let area = CANVAS;
        assert_spends_the_canvas(area, &split_row(area, &widths));
    }
}

/// The two-pane row must land where the old fixed splitter did, or every
/// saved workspace would open on a canvas that shifted under it.
#[test]
fn a_two_pane_row_puts_the_divider_on_the_share_it_was_given() {
    let area = CANVAS;
    for asked in [0.25_f32, 0.35, 0.5, 0.65, 0.75] {
        let areas = split_row(area, &[PaneWidth::Manual(asked), PaneWidth::Auto]);
        let (panes, dividers) = (areas.panes(), areas.dividers());
        let split = (centre(dividers[0]) - area.0) / extent(area);
        assert!(
            (split - asked).abs() < 1e-3,
            "asked for {asked}, divider landed at {split}"
        );
        assert_eq!(extent(dividers[0]), CANVAS_DIVIDER_PX);
        assert_eq!(panes[0].1, dividers[0].0);
        assert_eq!(dividers[0].1, panes[1].0);
        assert_spends_the_canvas(area, &areas);
    }
}

/// The shape the old model could not express at all: two context panes
/// beside the flow pane.
#[test]
fn a_three_pane_row_carves_two_seams_in_order() {
    let area = CANVAS;
    let areas = split_row(
        area,
        &[
            PaneWidth::Manual(0.175),
            PaneWidth::Manual(0.175),
            PaneWidth::Auto,
        ],
    );
    let panes = areas.panes();
    assert_eq!(panes.len(), 3);
    assert_eq!(areas.dividers().len(), 2);
    assert!(panes[0].1 <= panes[1].0);
    assert!(panes[1].1 <= panes[2].0);
    assert!(
        extent(panes[2]) > extent(panes[0]) + extent(panes[1]),
        "the flow pane keeps the majority of the canvas"
    );
    assert_spends_the_canvas(area, &areas);
}

#[test]
fn a_collapsed_pane_takes_its_rail_and_no_more() {
    let area = CANVAS;
    let areas = split_row(
        area,
        &[PaneWidth::Collapsed { restore: 0.35 }, PaneWidth::Auto],
    );
    let rail = extent(areas.panes()[0]);
    assert!(
        (rail - COLLAPSED_PANE_WIDTH_PX).abs() < 1.0,
        "a collapsed pane is a rail, got {rail} px"
    );
    assert!(
        rail > 0.0,
        "a collapsed pane is never zero — there would be nothing left to click"
    );
    assert_spends_the_canvas(area, &areas);
}

#[test]
fn every_pane_collapsed_still_spends_the_canvas() {
    let area = CANVAS;
    let widths = vec![PaneWidth::Collapsed { restore: 0.25 }; 3];
    let areas = split_row(area, &widths);
    assert_eq!(areas.panes().len(), 3);
    assert_spends_the_canvas(area, &areas);
}

/// A window dragged narrower than the panes' floors is a real state, and
/// the row must degrade rather than overflow: the panes get thin, the
/// canvas is still spent once, and nothing is painted outside it.
#[test]
fn a_canvas_too_narrow_for_its_panes_degrades_instead_of_overflowing() {
    let area = (0.0, 60.0);
    let areas = split_row(area, &[PaneWidth::Auto, PaneWidth::Auto, PaneWidth::Auto]);
    assert_eq!(areas.panes().len(), 3);
    for pane in areas.panes() {
        assert!(pane.0 >= area.0 - 1e-3);
        assert!(pane.1 <= area.1 + 1e-3);
        assert!(extent(*pane) >= 0.0, "a pane never has negative width");
    }
    assert_spends_the_canvas(area, &areas);
}

#[test]
fn a_zero_width_canvas_is_survived_rather_than_panicked_on() {
    let areas = split_row((0.0, 0.0), &[PaneWidth::Auto, PaneWidth::Auto]);
    assert_eq!(areas.panes().len(), 2);
    for pane in areas.panes() {
        assert!(extent(*pane) >= 0.0);
    }
}

#[test]
fn an_empty_row_draws_nothing() {
    let areas = split_row(CANVAS, &[]);
    assert!(areas.panes().is_empty());
    assert!(areas.dividers().is_empty());
}

/// The rail is near-zero without being zero, and that gap is the whole
/// design: a pane with no width has no handle, and a pane with no handle
/// cannot be brought back from the canvas it left.
#[test]
fn a_collapsed_pane_is_a_sliver_of_the_canvas_but_never_none_of_it() {
    let area = (0.0, 1920.0);
    let areas = split_row(
        area,
        &[PaneWidth::Collapsed { restore: 0.35 }, PaneWidth::Auto],
    );
    let share = extent(areas.panes()[0]) / extent(area);
    assert!(
        share < 0.01,
        "a rail taking {share} of the canvas is not a rail"
    );
    assert!(
        extent(areas.panes()[0]) > 0.0,
        "a rail with no width is the bug this exists to prevent"
    );
}

/// The hit area is bigger than the paint, and by enough to clear the floor
/// a pointer target is held to.
#[test]
fn the_rail_can_be_hit_even_though_it_is_thin() {
    // Read off a rail the splitter actually produced, rather than
    // comparing two literals: what matters is how far the hit area has to
    // reach past the paint that exists.
    let painted = extent(
        split_row(
            (0.0, 1920.0),
            &[PaneWidth::Collapsed { restore: 0.35 }, PaneWidth::Auto],
        )
        .panes()[0],
    );
    assert!(
        COLLAPSED_HIT_PX > painted,
        "the hit area must reach past the {painted}px it paints"
    );
}

/// The gesture that dismisses a pane has to be reachable before the pane's
/// own minimum stops the drag, or a trader could never reach it.
#[test]
fn the_collapse_threshold_is_inside_the_range_a_drag_can_reach() {
    // The threshold is in pixels and so is the floor, which is the whole
    // reason it stopped being a share of the canvas: as a share it sat
    // under the floor on a trading monitor and over it on a laptop, and
    // over it the floor never binds. Read at the widths a real window
    // takes, so the test says what it protects.
    for width in [1024.0_f32, 1280.0, 1600.0, 1920.0, 2560.0] {
        let floor_share = MIN_PANE_WIDTH_PX / width;
        let threshold_share = COLLAPSE_AT_PX / width;
        assert!(
            threshold_share < floor_share,
            "on a {width}px canvas the pane is dismissed at {threshold_share} \
             while its floor is {floor_share}, so every width between them \
             is unreachable"
        );
    }
}

/// The context column stacks its panes top to bottom, and spends its
/// height exactly once — the vertical twin of the row's own rule.
#[test]
fn a_column_stacks_top_to_bottom_and_spends_its_height_once() {
    let area = (0.0, 900.0);
    let areas = split_column(area, &[PaneWidth::Auto, PaneWidth::Auto]);
    let panes = areas.panes();
    assert_eq!(panes.len(), 2);
    assert_eq!(areas.dividers().len(), 1);
    assert!(panes[0].1 <= panes[1].0, "the first pane is the upper one");
    let spent: f32 = panes.iter().map(|pane| extent(*pane)).sum::<f32>()
        + areas
            .dividers()
            .iter()
            .map(|divider| extent(*divider))
            .sum::<f32>();
    assert!((spent - extent(area)).abs() < 1e-3, "spent {spent}");
    assert_eq!(panes[0].0, area.0);
    assert_eq!(panes[1].1, area.1);
}

/// The two axes are one function, so a divider dragged vertically behaves
/// exactly as one dragged horizontally. Asserted by transposing a canvas
/// and comparing the split it produces.
#[test]
fn a_column_splits_where_a_row_of_the_same_shares_would() {
    let widths = [PaneWidth::Manual(0.35), PaneWidth::Auto];
    let row = split_row((0.0, 1000.0), &widths);
    let column = split_column((0.0, 1000.0), &widths);
    assert!(
        (extent(row.panes()[0]) - extent(column.panes()[0])).abs() < 1e-3,
        "the same shares must carve the same extent on either axis: \
             row gave {} and column gave {}",
        extent(row.panes()[0]),
        extent(column.panes()[0])
    );
    assert!((extent(row.dividers()[0]) - extent(column.dividers()[0])).abs() < 1e-3);
}

#[test]
fn a_collapsed_pane_in_a_column_is_the_same_rail_a_row_gives() {
    let areas = split_column(
        (0.0, 900.0),
        &[PaneWidth::Collapsed { restore: 0.5 }, PaneWidth::Auto],
    );
    assert!(
        (extent(areas.panes()[0]) - COLLAPSED_PANE_WIDTH_PX).abs() < 1e-3,
        "a stacked rail came out {} px",
        extent(areas.panes()[0])
    );
}
