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

    tab.undo_drawing(PaneSide::Time(0));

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

/// Steps `intent` the way Ctrl+Z does from `current`, answering the pane stepped.
fn step(
    tabs: &mut [(u64, TestTab)],
    current: (u64, PaneSide),
    intent: fn() -> quantick_drawings::DrawingIntent,
) -> Option<(u64, PaneSide)> {
    let target = crate::tab::history::history_target(
        tabs.iter().map(|(id, tab)| (*id, tab)),
        current,
        &intent(),
    )?;
    let (_, tab) = tabs.iter_mut().find(|(id, _)| *id == target.0)?;
    tab.step_drawing_history(target.1, intent());
    Some(target)
}

/// Window 1 draws A1, window 2 draws B1, window 1 draws A2. From window 1,
/// Ctrl+Z takes A2 and A1 before it reaches B1, the newest step elsewhere;
/// Ctrl+Y then puts back window 1's own first, then window 2's.
#[test]
fn undo_empties_the_current_window_before_stepping_the_newest_elsewhere() {
    use quantick_drawings::DrawingIntent::{Redo, Undo};
    let (mine, other) = ((1, PaneSide::Flow), (2, PaneSide::Flow));
    let mut tabs = [(1, tab()), (2, tab())];
    place_selected(&mut tabs[0].1, PaneSide::Flow);
    place_selected(&mut tabs[1].1, PaneSide::Flow);
    place_selected(&mut tabs[0].1, PaneSide::Flow);

    let undo = || Undo;
    let order: Vec<_> = (0..4).map(|_| step(&mut tabs, mine, undo)).collect();
    assert_eq!(order, [Some(mine), Some(mine), Some(other), None]);
    assert_eq!(marks(&tabs[0].1, PaneSide::Flow), 0);
    assert_eq!(marks(&tabs[1].1, PaneSide::Flow), 0);

    let redo = || Redo;
    let order: Vec<_> = (0..4).map(|_| step(&mut tabs, mine, redo)).collect();
    assert_eq!(order, [Some(mine), Some(mine), Some(other), None]);
    assert_eq!(marks(&tabs[0].1, PaneSide::Flow), 2);
    assert_eq!(marks(&tabs[1].1, PaneSide::Flow), 1);
}

/// With nothing left on any chart of its own window, Ctrl+Z picks the pane
/// holding the newest step, not the first one found.
#[test]
fn undo_elsewhere_takes_the_newest_step_across_windows_and_panes() {
    let mut first = tab();
    first
        .time_panes
        .push(TestPane::time(100, DEFAULT_TIME_INTERVAL_MS));
    let mut tabs = [(1, first), (2, tab())];
    place_selected(&mut tabs[0].1, PaneSide::Time(0));
    place_selected(&mut tabs[1].1, PaneSide::Flow);
    place_selected(&mut tabs[0].1, PaneSide::Time(0));

    let undo = || quantick_drawings::DrawingIntent::Undo;
    let from = (1, PaneSide::Flow);
    let order: Vec<_> = (0..3).map(|_| step(&mut tabs, from, undo)).collect();
    assert_eq!(
        order,
        [
            Some((1, PaneSide::Time(0))),
            Some((2, PaneSide::Flow)),
            Some((1, PaneSide::Time(0))),
        ]
    );
}
