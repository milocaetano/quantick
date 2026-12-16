//! The toast's Undo restores the mark on the pane its Delete acted on.

use super::test_support::{TestPane, TestTab, tab};
use crate::pane_stack::TabPane;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DrawingTool, RECTANGLE_TOOL_ID};
use quantick_engine::DEFAULT_TIME_INTERVAL_MS;

/// A rectangle on `side`'s pane, left selected.
fn place_selected(tab: &mut TestTab, side: PaneSide) {
    let rectangle = DrawingTool::by_id(RECTANGLE_TOOL_ID).expect("registered tool");
    let set = &mut tab.pane_mut(side).drawings;
    set.place(rectangle, ChartPoint::at_time(0.0, 1.0, None));
    set.place(rectangle, ChartPoint::at_time(30.0, 2.0, None));
    let last = set.items().len() - 1;
    set.select(Some(last));
}

fn marks(tab: &TestTab, side: PaneSide) -> usize {
    tab.pane(side).drawings.items().len()
}

/// A mark stays selected on the flow pane while the trader deletes one on the
/// time pane. The drawing side still answers the flow pane, so an Undo that
/// asked it would pop the flow pane's last edit and leave the deleted mark gone.
#[test]
fn undo_on_the_deleted_side_restores_that_marks_not_the_selection_holders() {
    let mut tab = tab();
    tab.time_panes
        .push(TestPane::time(100, DEFAULT_TIME_INTERVAL_MS));
    place_selected(&mut tab, PaneSide::Time(0));
    place_selected(&mut tab, PaneSide::Flow);
    tab.pane_mut(PaneSide::Time(0)).drawings.select(Some(0));
    let deleted = tab
        .pane_mut(PaneSide::Time(0))
        .drawings
        .delete_selected(false);
    assert_eq!(deleted, quantick_drawings::DeleteOutcome::Deleted);
    assert_eq!(
        tab.drawing_side(),
        PaneSide::Flow,
        "flow still holds a selection"
    );
    let flow_undo_depth = tab.pane(PaneSide::Flow).drawings.undo_depth();

    tab.undo_drawing(Some(PaneSide::Time(0)));

    assert_eq!(
        marks(&tab, PaneSide::Time(0)),
        1,
        "the deleted mark is back"
    );
    assert_eq!(marks(&tab, PaneSide::Flow), 1);
    assert_eq!(
        tab.pane(PaneSide::Flow).drawings.undo_depth(),
        flow_undo_depth,
        "the flow pane's history was not touched"
    );
}
