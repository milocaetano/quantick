//! The toast's Undo restores the mark on the pane its Delete acted on.

use super::test_support::{TestPane, TestTab, tab};
use crate::pane_stack::TabPane;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DrawingIntent, DrawingTool, RECTANGLE_TOOL_ID};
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

type Tabs = quantick_workspace::arrangement::Arrangement<TestTab>;

/// Two windows, the first on screen; `first` is the first window's tab.
fn two_windows(first: TestTab) -> Tabs {
    use quantick_workspace::{arrangement::TabId, lifetime::WorkspaceId};
    let mut tabs = Tabs::new(WorkspaceId(0), TabId(1), first);
    let plan = tabs.plan_open();
    tabs.append(plan, tab());
    tabs.select(0);
    tabs
}

/// Presses `intent` `n` times; answers how many marks each window holds
/// after each press, so the order of what came off is visible.
fn press(tabs: &mut Tabs, n: usize, intent: fn() -> DrawingIntent) -> Vec<(usize, usize)> {
    let count = |tab: &TestTab| tab.sides().map(|side| marks(tab, side)).sum();
    (0..n)
        .map(|_| {
            drop(TestTab::apply_drawing_intent_on(tabs, intent()));
            (count(&tabs[0]), count(&tabs[1]))
        })
        .collect()
}

/// Window 1 draws A1, window 2 draws B1, window 1 draws A2. From window 1,
/// Ctrl+Z takes A2 and A1 before it reaches B1, the newest step elsewhere;
/// Ctrl+Y then puts back window 1's own first. Window 1 stays on screen.
#[test]
fn undo_empties_the_current_window_before_stepping_the_newest_elsewhere() {
    let mut tabs = two_windows(tab());
    place_selected(tabs.runtime_mut(0), PaneSide::Flow);
    place_selected(tabs.runtime_mut(1), PaneSide::Flow);
    place_selected(tabs.runtime_mut(0), PaneSide::Flow);
    let on_screen = tabs.active_id();

    let undone = press(&mut tabs, 4, || DrawingIntent::Undo);
    assert_eq!(undone, [(1, 1), (0, 1), (0, 0), (0, 0)]);
    let redone = press(&mut tabs, 4, || DrawingIntent::Redo);
    assert_eq!(redone, [(1, 0), (2, 0), (2, 1), (2, 1)]);
    assert_eq!(
        tabs.active_id(),
        on_screen,
        "the other window never comes forward"
    );
}

/// With nothing left on the pane being drawn on, Ctrl+Z takes the newest
/// step held anywhere, here a sibling pane of the same window, not the
/// first pane found.
#[test]
fn undo_elsewhere_takes_the_newest_step_across_windows_and_panes() {
    let mut first = tab();
    first
        .time_panes
        .push(TestPane::time(100, DEFAULT_TIME_INTERVAL_MS));
    let mut tabs = two_windows(first);
    place_selected(tabs.runtime_mut(0), PaneSide::Time(0));
    place_selected(tabs.runtime_mut(1), PaneSide::Flow);
    place_selected(tabs.runtime_mut(0), PaneSide::Time(0));
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        tabs.runtime_mut(0).pane_mut(side).drawings.select(None);
    }
    assert_eq!(tabs[0].drawing_side(), PaneSide::Flow);

    let undone = press(&mut tabs, 3, || DrawingIntent::Undo);
    assert_eq!(undone, [(1, 1), (1, 0), (0, 0)]);
}
