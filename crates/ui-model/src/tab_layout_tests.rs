#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The layout reads and the indicator panes over session tabs on the test
//! shell: addressing, the registry's deferred view state, and an indicator
//! edit mirrored across the two panes of one layout.

use std::time::Instant;

use quantick_chart::indicator_registry::IndicatorRegistry;
use quantick_chart::state::BarSpec;
use quantick_chart_interaction::pane::PaneSide;
use quantick_session::pane_stack::TabPane as _;
use quantick_session::tab::test_support::{FakePort, TestPane, TestShell, TestTab};
use quantick_session::tab_core::Now;
use quantick_stores::indicator_state::SavedKind;
use quantick_stores::script_library::ScriptLibrary;
use quantick_workspace::arrangement::TabId;
use quantick_workspace::layout_commit::LayoutSave;

use super::*;
use crate::indicator_layout::{IndicatorEdit, IndicatorLayout};

const WORKSPACE: WorkspaceId = WorkspaceId(1);
const TAB: u64 = 7;
const FLOW: PaneAt = (TAB, PaneSide::Flow);
const CONTEXT: PaneAt = (TAB, PaneSide::Time(0));
const SCRIPT: &str = "overlay.pine";
const OVERLAY: &str = "//@version=5\nindicator(\"overlay\")\nplot(close)\n";

/// A tab on `binance`/`TESTUSDT` whose flow pane is `flow` and, when
/// `context` names one, a one-minute context pane beside it.
fn tab(flow: u64, context: Option<u64>) -> TestTab {
    let now = Now {
        at: Instant::now(),
        wall_ms: 0,
    };
    let dir = crate::scratch::thread_dir("tab-layout");
    let (feed, symbol, port) = ("binance".into(), "TESTUSDT".into(), FakePort::default());
    let mut tab = Tab::new(flow, feed, symbol, BarSpec::Tick(50), port, dir, now);
    tab.time_panes
        .extend(context.map(|id| TestPane::time(id, 60_000)));
    tab
}

/// Tab `TAB` with flow pane 10 and context pane 11, both on the active
/// layout, and the layout store's save clock at rest.
struct Desk {
    tabs: Arrangement<TestTab>,
    registry: IndicatorRegistry,
    store: LayoutStore,
    library: ScriptLibrary,
    orders: crate::input_orders::InputOrders,
}

impl Desk {
    fn new() -> Self {
        let mut tabs = Arrangement::new(WORKSPACE, TabId(TAB), tab(10, Some(11)));
        let book = LayoutBook::starter(Vec::new());
        let mut store = LayoutStore::new(book, "unused".into(), false);
        let named = Some(store.book().active_id());
        for pane in tabs.runtime_mut(0).panes_mut() {
            pane.layout.view = store.session_mut().register_in(TAB, pane.id, named);
            store.session_mut().seed(pane.id, None, None);
        }
        store.take_flush();
        Self {
            tabs,
            registry: IndicatorRegistry::new(WORKSPACE),
            store,
            library: ScriptLibrary::default(),
            orders: Default::default(),
        }
    }

    fn layout(&mut self) -> IndicatorLayout<'_, Tabs<&mut Arrangement<TestTab>>> {
        IndicatorLayout {
            panes: Tabs(&mut self.tabs),
            registry: &mut self.registry,
            store: &mut self.store,
            library: &self.library,
            orders: &mut self.orders,
            now: Instant::now(),
        }
    }

    fn reads(&self) -> LayoutRead<'_, TestShell> {
        let (tabs, store) = (&self.tabs, &self.store);
        LayoutRead { tabs, store }
    }

    /// Attach library script `overlay.pine`, holding `text`, as the trader
    /// does: on the pane's core, then the layout mirrors it from the library.
    fn attach(&mut self, at: PaneAt, text: &str) -> TabSlot {
        let dir = crate::scratch::thread_dir("tab-layout-scripts");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(SCRIPT), text).unwrap();
        self.library = ScriptLibrary::scan_dir(&dir);
        let pane = self.tabs.pane_at_mut(at).expect("pane").core_mut();
        let (name, text) = (SCRIPT.into(), text.into());
        let attached = (self.registry).attach_script(pane, at, name, text, false);
        let target = attached.target;
        self.layout().apply(IndicatorEdit::Attached(attached));
        // As `IndicatorManager::watch_attachment` does, after the mirroring:
        // the peers have registered their watches, now the origin does.
        let index = (self.library.entries().iter()).position(|entry| entry.name == SCRIPT);
        if let Some(index) = index
            && let Some((_, mtime)) = self.library.file_info(index)
        {
            self.registry.watch_script(target, index, mtime);
        }
        target
    }

    /// Let every worker answer and every pane take its answers.
    fn settle(&mut self) {
        for pane in self.tabs.runtime_mut(0).panes_mut() {
            pane.indicator_worker.flush();
            pane.apply_indicator_events();
        }
    }

    fn views(&self, at: PaneAt) -> &IndicatorViews {
        &self.tabs.pane_at(at).expect("pane").indicators
    }

    fn assert_one_save(&mut self) {
        assert_eq!(self.store.take_flush(), LayoutSave::Write, "one save");
        assert_eq!(self.store.take_flush(), LayoutSave::Wait, "only one");
    }
}

#[test]
fn addresses_list_every_built_pane_and_refuse_a_context_slot_never_built() {
    let mut tabs = Arrangement::new(WORKSPACE, TabId(TAB), tab(10, Some(11)));
    let plan = tabs.plan_open();
    tabs.append(plan, tab(20, None));
    let other = tabs.id_at(1);
    let listed: Vec<_> = tabs.addresses().collect();
    assert_eq!(listed, [FLOW, CONTEXT, (other, PaneSide::Flow)]);
    assert_eq!(tabs.pane_at_mut(CONTEXT).map(|pane| pane.id), Some(11));
    let unbuilt = (other, PaneSide::Time(0));
    assert_eq!(tabs[1].pane(unbuilt.1).id, 20, "the tab falls back to flow");
    assert!(tabs.pane_at(unbuilt).is_none(), "the address refuses it");
    assert!(tabs.pane_at((99, PaneSide::Flow)).is_none());
}

#[test]
fn a_queued_view_state_lands_only_on_its_own_workspace_and_pane() {
    let mut desk = Desk::new();
    let pane = desk.tabs.pane_at_mut(FLOW).unwrap().core_mut();
    let slot = pane.show_unloaded("gone.pine", "gone".into(), "missing".into());
    let own = TabSlot {
        workspace: WORKSPACE,
        pane: 10,
        tab: TAB,
        side: PaneSide::Flow,
        slot,
    };
    let mut tabs = Tabs(&mut desk.tabs);
    assert!(tabs.view_mut(own).is_some());
    let foreign = TabSlot {
        workspace: WorkspaceId(2),
        ..own
    };
    assert!(tabs.view_mut(foreign).is_none(), "another workspace's slot");
    let moved = TabSlot { pane: 11, ..own };
    assert!(tabs.view_mut(moved).is_none(), "the address holds pane 10");
}

#[test]
fn both_panes_read_the_layout_they_were_seeded_on() {
    let desk = Desk::new();
    let reads = desk.reads();
    let active = desk.store.book().active_id();
    assert_eq!(reads.pane_layout(TAB, PaneSide::Flow), active);
    assert_eq!(reads.pane_layout(TAB, PaneSide::Time(0)), active);
    assert_eq!(reads.focused_pane_layout(), active);
    assert_eq!(reads.shown_count(active), 0);
    assert!(!reads.drawing_gesture_on("binance", "TESTUSDT", "ETHUSDT"));
    let shown = market_of(&desk.tabs[0]);
    assert_eq!(shown, ("binance", "TESTUSDT"));
    let progress = desk.store.market().bar_progress_for(Some(shown));
    assert_eq!(reads.bar_progress_on(TAB), progress);
}

/// The toolbar's native add: mirrored onto the other pane of the layout,
/// one save, and an unknown id still takes a slot, as an error, on both.
/// A remove asked on the other pane takes both away, with one more save.
#[test]
fn a_native_add_mirrors_two_panes_and_a_remove_from_the_other_takes_both() {
    for (id, has_error) in [("native.ema", false), ("native.nonesuch", true)] {
        let mut desk = Desk::new();
        let pane = desk.tabs.pane_at_mut(FLOW).unwrap().core_mut();
        let attached = desk.registry.attach_native(pane, FLOW, id);
        desk.layout().apply(IndicatorEdit::Attached(attached));
        desk.settle();
        desk.assert_one_save();
        assert!(desk.registry.operator_slots().is_empty());
        let targets = desk.registry.slot_kinds().to_vec();
        assert_eq!(targets.len(), 2);
        for (target, kind) in &targets {
            assert_eq!(target.tab, TAB);
            assert_eq!(*kind, SavedKind::Native { id: id.into() });
            let views = desk.views((target.tab, target.side)).all();
            assert_eq!(views.len(), 1);
            assert_eq!(views[0].error.is_some(), has_error, "{id}");
        }
        let active = desk.store.book().active_id();
        assert_eq!(desk.reads().shown_count(active), 1);
        let other = targets.iter().find(|(t, _)| t.side == CONTEXT.1).unwrap();
        desk.layout().apply(IndicatorEdit::Remove(other.0));
        desk.settle();
        desk.assert_one_save();
        assert!(desk.registry.slot_kinds().is_empty());
        assert!(desk.views(FLOW).all().is_empty());
        assert!(desk.views(CONTEXT).all().is_empty());
        assert_eq!(desk.reads().shown_count(active), 0);
    }
}

/// A script the trader adds reaches both panes under the same pane-local
/// slot number, and the layout records it once.
#[test]
fn a_script_add_mirrors_two_panes_under_colliding_slot_numbers() {
    let mut desk = Desk::new();
    let origin = desk.attach(FLOW, OVERLAY);
    desk.settle();
    desk.assert_one_save();
    let targets: Vec<_> = desk.registry.slot_kinds().iter().map(|(t, _)| *t).collect();
    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].slot, targets[1].slot, "pane-local numbers");
    for at in [FLOW, CONTEXT] {
        let views = desk.views(at).all();
        assert_eq!(views.len(), 1);
        assert!(views[0].error.is_none());
        assert!(views[0].label().contains("overlay"));
    }
    let active = desk.store.book().active_id();
    let entries = &desk.store.book().get(active).unwrap().indicators;
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].kind,
        SavedKind::Script {
            name: SCRIPT.into()
        }
    );
    // Removed from the pane the trader did not add it on: the legend captures
    // that address, and mirroring must not reinterpret it.
    let other = targets.iter().find(|target| target.side == CONTEXT.1);
    let other = *other.expect("the context pane's slot");
    assert_ne!(other.side, origin.side);
    desk.layout().apply(IndicatorEdit::Remove(other));
    desk.settle();
    desk.assert_one_save();
    assert!(desk.registry.slot_kinds().is_empty());
    assert!(desk.views(FLOW).all().is_empty());
    assert!(desk.views(CONTEXT).all().is_empty());
    assert_eq!(desk.reads().shown_count(active), 0);
}

/// A script that does not parse still takes a slot on both panes, as an
/// error the trader can repair from either.
#[test]
fn a_broken_script_keeps_an_error_slot_on_both_panes() {
    let mut desk = Desk::new();
    desk.attach(FLOW, "//@version=5\nindicator(\"broken\")\nplot(\n");
    desk.settle();
    desk.assert_one_save();
    assert_eq!(
        desk.registry.script_files().len(),
        2,
        "both follow the file"
    );
    assert_eq!(desk.registry.slot_kinds().len(), 2);
    let active = desk.store.book().active_id();
    let entries = &desk.store.book().get(active).unwrap().indicators;
    assert_eq!(
        entries[0].kind,
        SavedKind::Script {
            name: SCRIPT.into()
        }
    );
    for at in [FLOW, CONTEXT] {
        let views = desk.views(at).all();
        assert_eq!(views.len(), 1);
        assert!(views[0].error.is_some(), "visible for repair");
    }
}

/// The marks a pane lends the drawing desk are its core's, at its bars.
#[test]
fn a_panes_marks_are_its_cores_layout_at_its_bars() {
    let mut desk = Desk::new();
    let pane = desk.tabs.pane_at_mut(CONTEXT).unwrap();
    let spec = *pane.series.state.spec();
    let layout: *const _ = &pane.layout;
    let marks = marks_of(pane);
    assert!(marks.now == spec);
    assert!(std::ptr::eq(&*marks.layout, layout));
    let read = layout_pane(desk.tabs.pane_at(CONTEXT).unwrap());
    assert_eq!(read.id, 11);
}
