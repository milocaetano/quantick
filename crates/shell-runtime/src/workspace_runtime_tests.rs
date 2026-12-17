#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The workspace runtime over session tabs on the test shell: a captured
//! indicator target is refused once its workspace, tab, pane or slot is gone,
//! whatever has focus, and a reordered context pane never retargets it.

use std::time::Instant;

use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::state::BarSpec;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_handlers::layout::LayoutOwner as _;
use quantick_paper::trading_lock::store::{DAY_FILE, HostedLock, RULES_FILE};
use quantick_session::pane_stack::TabPane as _;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestPane, TestShell, TestTab, test_config};
use quantick_session::tab_core::Now;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::layout_dialogs::{self, Effects, Intent, Model};
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::canvas_layout::CanvasLayout;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::{ResourceError, WorkspaceId};

use super::{RuntimeHomes, WorkspaceRuntime};
use crate::layout_adapter::{LayoutAdapter, LayoutChrome};

quantick_test_support::scratch!();

/// The context panes' moves the layout adapter told the window's chrome.
#[derive(Default)]
struct Chrome {
    moved: Vec<(u64, usize, usize)>,
    dialogs: layout_dialogs::State,
}

impl LayoutChrome<TestShell> for Chrome {
    fn note(&mut self, _message: String, _now: Instant) {}
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize) {
        self.moved.push((tab, from, to));
    }
    fn leave_inline_edit(&mut self, _tabs: &mut Arrangement<TestTab>, _: u64, _: PaneSide) {}
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        <Model as quantick_ui_model::Model>::update(&mut self.dialogs, intent)
    }
}

/// A workspace whose stores live under its own scratch folder, opened on a
/// `TESTUSDT` tab with a flow pane and two one-minute context panes.
struct Desk {
    dir: ScratchDir,
    runtime: WorkspaceRuntime<TestShell>,
    chrome: Chrome,
}

/// A tab whose flow pane is `first` and whose context panes follow it.
fn tab_in(dir: &ScratchDir, name: &str, first: u64) -> TestTab {
    let now = Now {
        at: Instant::now(),
        wall_ms: 0,
    };
    let (feed, symbol, port) = ("binance".into(), "TESTUSDT".into(), FakePort::default());
    let mut tab = Tab::new(
        first,
        feed,
        symbol,
        BarSpec::Tick(50),
        port,
        dir.join(name),
        now,
    );
    (tab.time_panes).extend([1, 2].map(|n| TestPane::time(first + n, 60_000)));
    tab.set_layout(CanvasLayout::TimeTimeAndFlow);
    tab
}

impl Desk {
    fn new() -> Self {
        let dir = ScratchDir::new("workspace-runtime");
        let homes = RuntimeHomes {
            stores: ResolvedStorePaths {
                symbols: dir.join("symbols.toml"),
                chart_layers: dir.join("chart-layers.toml"),
                footprint_settings: dir.join("footprint.toml"),
                indicator_presets: dir.join("indicator-presets.toml"),
                ui_state: dir.join("ui-state.toml"),
                bubble_assets: dir.join("bubble-assets.toml"),
            },
            alerts: dir.join("alerts.toml"),
            theme: dir.join("theme.toml"),
            footprint_preset: dir.join("footprint-preset.toml"),
            paper_state: dir.join("paper-state.toml"),
            open_book: WorkspaceBookStore::open_beside,
        };
        let book = LayoutBook::starter(Vec::new());
        let layouts = LayoutStore::new(book, dir.join("layouts.toml"), false);
        let lock = HostedLock::open(dir.join(RULES_FILE), dir.join(DAY_FILE));
        let tab = tab_in(&dir, "first", 10);
        let opening = (dir.join("trades"), 60);
        let runtime = WorkspaceRuntime::new(tab, homes, layouts, opening, lock, &test_config());
        Self {
            dir,
            runtime,
            chrome: Chrome::default(),
        }
    }

    /// An operator's script on the active tab's `side` pane, its view born.
    fn attach(&mut self, side: PaneSide) -> TabSlot {
        let runtime = &mut self.runtime;
        let (tab, index) = (runtime.tabs.active_id(), runtime.tabs.active_index());
        let pane = runtime.tabs.runtime_mut(index).pane_mut(side);
        let text = "indicator(\"owned\")\nplot(close)".to_owned();
        let registry = &mut runtime.indicators.registry;
        let attached = registry.attach_script(&mut **pane, (tab, side), "owned".into(), text, true);
        pane.indicator_worker.flush();
        pane.apply_indicator_events();
        attached.target
    }

    fn adapter(&mut self) -> LayoutAdapter<'_, TestShell, &mut Chrome> {
        let runtime = &mut self.runtime;
        let (store, book) = runtime.workspace.files.layouts_with_book();
        LayoutAdapter {
            active: runtime.tabs.active_index(),
            tabs: &mut runtime.tabs,
            indicators: &mut runtime.indicators,
            store,
            book,
            chrome: &mut self.chrome,
        }
    }
}

/// Every part of a captured address is checked on its own: a foreign
/// workspace, a closed tab, a replaced pane and an unknown slot are each
/// refused with their own reason, and focus moving elsewhere changes none.
#[test]
fn a_captured_target_is_refused_once_any_part_of_it_is_gone() {
    let mut desk = Desk::new();
    let target = desk.attach(PaneSide::Flow);
    assert_eq!(desk.runtime.validate_target(target), Ok(()));
    let (foreign, tab) = (WorkspaceId(999), u64::MAX);
    let (pane, slot) = (target.pane + 1000, SlotId(u64::MAX));
    for (invalid, reason) in [
        (
            TabSlot {
                workspace: foreign,
                ..target
            },
            ResourceError::ForeignWorkspace,
        ),
        (TabSlot { tab, ..target }, ResourceError::MissingTab),
        (TabSlot { pane, ..target }, ResourceError::MissingPane),
        (TabSlot { slot, ..target }, ResourceError::MissingSlot),
    ] {
        assert_eq!(desk.runtime.validate_target(invalid), Err(reason));
    }
    let plan = desk.runtime.tabs.plan_open();
    let other = tab_in(&desk.dir, "second", 20);
    desk.runtime.tabs.append(plan, other);
    desk.runtime.tabs.select(1);
    assert_ne!(target.tab, desk.runtime.tabs.active_id());
    assert_eq!(desk.runtime.validate_target(target), Ok(()));
    assert_ne!(desk.runtime.target_slot(target.slot), target);
}

/// A context pane moved down the stack takes its slots along: the address
/// captured before the move names a place that now holds another pane, and
/// only the moved address resolves.
#[test]
fn a_reordered_context_pane_never_retargets_a_captured_slot() {
    let mut desk = Desk::new();
    let target = desk.attach(PaneSide::Time(0));
    assert!(desk.adapter().move_context_pane(target.tab, 1, 2));
    assert_eq!(desk.chrome.moved, [(target.tab, 1, 2)]);
    assert_eq!(
        desk.runtime.validate_target(target),
        Err(ResourceError::MissingPane)
    );
    let moved = TabSlot {
        side: PaneSide::Time(1),
        ..target
    };
    assert_eq!(desk.runtime.validate_target(moved), Ok(()));
    assert!(desk.runtime.indicators.registry.contains(moved));
}
