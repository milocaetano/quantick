use super::*;
use crate::arrangement::RestoreEffect;
use crate::arrangement::{
    tab_drag::Gesture,
    window_commands::{WindowCommand, WindowCommandError},
    windows::WindowId,
};

#[derive(Debug, PartialEq)]
struct Fake {
    symbol: &'static str,
    closed: bool,
}
impl TabRuntime for Fake {
    fn feed(&self) -> &str {
        "feed"
    }
    fn symbol(&self) -> &str {
        self.symbol
    }
    fn close(&mut self) {
        self.closed = true;
    }
}
fn fake(symbol: &'static str) -> Fake {
    Fake {
        symbol,
        closed: false,
    }
}
fn three() -> Arrangement<Fake> {
    let mut tabs = Arrangement::new(crate::lifetime::WorkspaceId(0), TabId(7), fake("A"));
    for symbol in ["B", "C"] {
        let plan = tabs.plan_open();
        tabs.append(plan, fake(symbol));
    }
    tabs
}
fn symbols(tabs: &Arrangement<Fake>) -> Vec<&'static str> {
    tabs.iter().map(|tab| tab.symbol).collect()
}

#[test]
fn opening_appends_in_physical_order_with_fresh_identities() {
    let tabs = three();
    assert_eq!(symbols(&tabs), ["A", "B", "C"]);
    let ids: Vec<u64> = tabs.iter_with_ids().map(|(id, _)| id).collect();
    assert_eq!(ids, [7, 8, 9]);
    assert_eq!(
        (tabs.id_at(2), tabs.position(8), tabs.position(42)),
        (9, Some(1), None)
    );
    assert_eq!(tabs.by_id(9).map(|tab| tab.symbol), Some("C"));
    assert_eq!(tabs[1].symbol, "B");
    assert_eq!(
        (tabs.len(), tabs.active_index(), tabs.active_id()),
        (3, 2, 9)
    );
}

#[test]
fn selection_and_cycle_wrap_while_a_single_tab_ignores_cycling() {
    let mut tabs = three();
    tabs.select(0);
    assert_eq!((tabs.active_index(), tabs.active_id()), (0, 7));
    tabs.cycle(-1);
    assert_eq!(tabs.active_index(), 2);
    tabs.cycle(1);
    assert_eq!(tabs.active_index(), 0);
    tabs.select(99);
    assert_eq!(tabs.active_index(), 0, "an out-of-range select is ignored");
    let mut single = Arrangement::new(crate::lifetime::WorkspaceId(0), TabId(0), fake("A"));
    single.cycle(1);
    assert_eq!(single.active_index(), 0);
}

#[test]
fn closing_removes_closes_and_hands_back_the_runtime() {
    let mut tabs = three();
    let plan = tabs.plan_close(1).unwrap();
    let closed = tabs.close_planned(plan).unwrap();
    assert_eq!(
        (closed.id, closed.runtime.symbol, closed.runtime.closed),
        (8, "B", true)
    );
    assert_eq!(symbols(&tabs), ["A", "C"]);
    assert!(tabs.iter().all(|tab| !tab.closed));
    assert_eq!(tabs.position(8), None);
}

#[test]
fn a_closed_tabs_id_is_never_handed_out_again() {
    let mut tabs = three();
    let plan = tabs.plan_close(2).unwrap();
    assert_eq!(tabs.close_planned(plan).unwrap().id, 9);
    let plan = tabs.plan_open();
    tabs.append(plan, fake("D"));
    assert_eq!(tabs.active_id(), 10, "tab IDs are not recycled");
}

#[test]
fn the_last_tab_cannot_be_closed_and_a_stale_plan_is_refused() {
    let single = Arrangement::new(crate::lifetime::WorkspaceId(0), TabId(0), fake("A"));
    assert_eq!(single.plan_close(0).err(), Some(ArrangementError::LastTab));
    let mut tabs = three();
    let stale = tabs.plan_close(0).unwrap();
    tabs.select(1);
    assert_eq!(
        tabs.validate_transition(&stale),
        Err(ArrangementError::StaleTransition)
    );
    assert_eq!(
        tabs.close_planned(stale).err(),
        Some(ArrangementError::StaleTransition)
    );
    assert_eq!(tabs.len(), 3);
    assert!(
        tabs.iter().all(|tab| !tab.closed),
        "a refused close settles no runtime"
    );
}

#[test]
fn mutable_borrows_reach_runtimes_but_not_identity_or_order() {
    let mut tabs = three();
    tabs.runtime_mut(0).symbol = "X";
    tabs.get_mut(1).unwrap().symbol = "Y";
    tabs.by_id_mut(9).unwrap().symbol = "Z";
    for (_, tab) in tabs.iter_with_ids_mut() {
        tab.closed = true;
    }
    assert_eq!(symbols(&tabs), ["X", "Y", "Z"]);
    assert_eq!(
        tabs.iter_with_ids().map(|(id, _)| id).collect::<Vec<_>>(),
        [7, 8, 9]
    );
    assert!(tabs.get(3).is_none());
}

#[test]
fn named_restore_opens_the_saved_market_and_closes_the_stale_one() {
    let mut tabs = Arrangement::new(crate::lifetime::WorkspaceId(0), TabId(0), fake("old"));
    tabs.begin_restore(RestoreMode::Named, 1, Some(("feed", "new")), 0)
        .unwrap();
    let mut closed = Vec::new();
    loop {
        let step = tabs.restore_step();
        let effect = step.effect();
        if let Some(plan) = tabs.plan_restore(&step) {
            match plan.effect() {
                Effect::Append { .. } => tabs.append(plan, fake("new")),
                Effect::Remove { .. } => closed.push(tabs.close_planned(plan).unwrap()),
                Effect::Select => tabs.commit_selection(plan),
            }
        }
        tabs.advance_restore(step);
        if effect == RestoreEffect::Finish {
            break;
        }
    }
    assert_eq!(symbols(&tabs), ["new"]);
    assert_eq!(closed.len(), 1);
    assert!(closed[0].runtime.closed && closed[0].runtime.symbol == "old");
}

#[test]
fn fixture_helpers_rebuild_a_single_tab_owner() {
    let tabs = Arrangement::new(crate::lifetime::WorkspaceId(0), TabId(0), fake("A"))
        .with_fixture_identity(41);
    assert_eq!(
        (tabs.active_id(), tabs.last().map(|tab| tab.symbol)),
        (41, Some("A"))
    );
    assert_eq!(tabs.into_single_runtime(), fake("A"));
}

#[test]
fn moving_presentations_keeps_the_same_live_runtime_objects() {
    use crate::arrangement::windows::{TransferTarget, WindowId};
    let mut tabs = three();
    let address = tabs.by_id(8).unwrap() as *const Fake;
    let child = tabs
        .transfer_tab(TabId(8), TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    assert_eq!(tabs.by_id(8).unwrap() as *const Fake, address);
    assert_eq!(tabs.active_id(), 8);
    tabs.present_window(WindowId::ROOT).unwrap();
    tabs.select(tabs.position(7).unwrap());
    tabs.present_window(child).unwrap();
    assert_eq!(tabs.active_id(), 8, "each window retains its selection");
    for window in [child, WindowId::ROOT] {
        tabs.present_window(window).unwrap();
        let shown = [7, 8, 9, 42].map(|id| tabs.shown(id).is_some());
        assert_eq!(shown, [true, true, false, false], "presenting {window:?}");
    }
    tabs.transfer_tab(TabId(8), TransferTarget::Window(WindowId::ROOT), 0)
        .unwrap();
    assert_eq!(tabs.by_id(8).unwrap() as *const Fake, address);
    assert_eq!(
        tabs.window_indices(WindowId::ROOT).collect::<Vec<_>>(),
        [1, 0, 2]
    );
    assert!(tabs.iter().all(|tab| !tab.closed));
    assert_eq!(
        symbols(&tabs),
        ["A", "B", "C"],
        "one store still drains each runtime once"
    );
}

#[test]
fn colliding_local_ids_and_generations_cannot_accept_foreign_transitions() {
    let mut first = Arrangement::new(crate::lifetime::WorkspaceId(7), TabId(0), fake("A"));
    let mut second = Arrangement::new(crate::lifetime::WorkspaceId(8), TabId(0), fake("A"));
    for tabs in [&mut first, &mut second] {
        let plan = tabs.plan_open();
        tabs.append(plan, fake("B"));
    }
    let foreign = first.plan_close(0).unwrap();
    assert!(matches!(
        second.close_planned(foreign),
        Err(ArrangementError::ForeignOwner)
    ));
    assert_eq!(second.len(), 2);
    assert!(second.iter().all(|tab| !tab.closed));
    let append = first.plan_open();
    assert_eq!(
        second.validate_transition(&append),
        Err(ArrangementError::ForeignOwner)
    );
    first
        .begin_restore(RestoreMode::Named, 1, Some(("feed", "C")), 0)
        .unwrap();
    second
        .begin_restore(RestoreMode::Named, 1, Some(("feed", "C")), 0)
        .unwrap();
    let step = first.restore_step();
    // Independent restore epochs and equal market IDs are still foreign.
    let facts = Entries(&second.runtimes);
    assert!(matches!(
        second.lifecycle.plan_restore(&step, &facts),
        Err(ArrangementError::ForeignOwner)
    ));
}

/// The saved window numbers, the active tab, and each window's tabs after.
type Restored = ([u64; 3], usize, [&'static [u64]; 2]);

/// A window number as the file holds it: the main window's is absent.
fn number(window: u64) -> Option<u64> {
    (window != 0).then_some(window)
}

/// A saved desk's detached windows come back: tabs sharing a saved number
/// share a window, the lowest number stays in the main one, and the saved
/// active tab is the one focused.
#[test]
fn saved_window_numbers_put_the_tabs_back_into_their_windows() {
    let rows: [Restored; 3] = [
        ([0, 3, 3], 1, [&[7], &[8, 9]]),
        ([0, 4, 0], 0, [&[7, 9], &[8]]),
        // The main window had given all its tabs away: the lowest takes it.
        ([2, 5, 2], 2, [&[7, 9], &[8]]),
    ];
    for (saved, active, expected) in rows {
        let mut tabs = three();
        tabs.restore_windows(&saved.map(number), active);
        let windows = tabs.windows().windows();
        let held: Vec<Vec<u64>> = (windows.iter())
            .map(|window| window.tabs().iter().map(|tab| tab.0).collect())
            .collect();
        assert_eq!(held, expected, "{saved:?}");
        assert_eq!(windows[0].id, WindowId::ROOT, "{saved:?}");
        assert_eq!(tabs.active_id(), 7 + active as u64, "{saved:?}");
        assert_eq!(tabs.captured_active_index(), {
            let order: Vec<u64> = tabs.iter_presented_ids().collect();
            order
                .iter()
                .position(|id| *id == 7 + active as u64)
                .unwrap()
        });
    }
}

/// The main window's close quits the program, which no call may do, so the
/// window call refuses it and leaves every window as it was.
#[test]
fn the_window_call_refuses_to_close_the_main_window() {
    let mut tabs = three();
    tabs.restore_windows(&[0, 1, 1].map(number), 0);
    let mut gesture = Gesture::default();
    let close = WindowCommand::Close {
        window: WindowId::ROOT,
    };
    let refused = tabs.apply_window_command(close, &mut gesture);
    assert_eq!(refused.err(), Some(WindowCommandError::MainWindow));
    assert_eq!(tabs.windows().windows().len(), 2);
}
