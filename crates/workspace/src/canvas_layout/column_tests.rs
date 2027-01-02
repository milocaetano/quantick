//! The column painter's frame with a side folded, and a stack with a chart
//! folded: a fold costs no width; open, the divider stands.

use super::*;

const START: f32 = 44.0;
const WIDTH: f32 = 1320.0;

fn frame(folds: (bool, bool)) -> ColumnFrame {
    column_frame(CanvasLayout::TimeAndFlow, 1, (START, WIDTH), 0.4, folds)
}

#[test]
fn a_folded_side_leaves_the_whole_width_to_the_other() {
    let whole = (START, START + WIDTH);
    let context = frame((true, false));
    assert!(context.context_folded && context.time.is_none());
    assert_eq!(context.flow, whole);

    let flow = frame((false, true));
    assert!(flow.flow_folded && !flow.show_flow);
    assert_eq!(flow.time, Some(whole));

    let open = frame((false, false));
    let (time, divider) = (open.time.unwrap(), open.divider.unwrap());
    assert_eq!(
        (time.1, divider.1),
        (divider.0, open.flow.0),
        "open: the divider stands"
    );
}

/// The pane floor widens what a narrow or stale split draws, never the
/// trader's own number: the window widened again shows what was stored.
#[test]
fn the_floor_is_drawn_and_never_stored() {
    let lay = |fraction, width, folds| {
        column_frame(
            CanvasLayout::TimeAndFlow,
            1,
            (START, width),
            fraction,
            folds,
        )
    };
    let column = |frame: ColumnFrame| {
        let time = frame.time.expect("the context column is open");
        time.1 - time.0
    };
    let stored = 0.35;
    let wide = lay(stored, 1100.0, (false, false));
    let narrow = column(lay(stored, 430.0, (false, false)));
    assert!(
        narrow >= MIN_PANE_WIDTH_PX - CANVAS_DIVIDER_PX / 2.0 - 1e-3,
        "{narrow} px at a 430 px canvas"
    );
    assert_eq!(lay(stored, 1100.0, (false, false)), wide);

    let stale = 0.072;
    let open = column(lay(stale, WIDTH, (false, false)));
    assert!(
        open >= MIN_PANE_WIDTH_PX - CANVAS_DIVIDER_PX / 2.0 - 1e-3,
        "{open} px for a stale split"
    );
    let folded = lay(stale, WIDTH, (true, false));
    assert!(folded.context_folded);
    assert_eq!(folded.flow, (START, START + WIDTH));
}

/// However many neighbours fold, the open charts either side keep the one
/// divider between them, a fold at the column's edge costs nothing, and every
/// seam of a run is that one place.
#[test]
fn folded_neighbours_cost_one_divider_and_none_at_the_edge() {
    let (open, fold) = (PaneWidth::Auto, PaneWidth::Collapsed { restore: 0.2 });
    let half = CANVAS_DIVIDER_PX / 2.0;
    for folds in 1..=3 {
        let mut heights = vec![fold; folds + 2];
        (heights[0], heights[folds + 1]) = (open, open);
        let laid = split(0.0, 900.0, &heights);
        let (panes, dividers) = (laid.panes(), laid.dividers());
        assert_eq!(panes[0], (0.0, 450.0 - half), "{folds} between");
        assert_eq!(panes[folds + 1], (450.0 + half, 900.0), "{folds} between");
        assert!(dividers.iter().all(|at| *at == dividers[0]), "one place");
        for edge in [&heights[1..], &heights[..=folds]] {
            let laid = split(0.0, 900.0, edge);
            let at = edge.iter().position(|width| *width == open).unwrap();
            assert_eq!(laid.panes()[at], (0.0, 900.0), "{folds} at the edge");
        }
    }
}
