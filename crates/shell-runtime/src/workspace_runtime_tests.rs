#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The workspace runtime over session tabs on the test shell: a captured
//! indicator target is refused once its workspace, tab, pane or slot is gone,
//! whatever has focus, and a reordered context pane never retargets it. Its
//! health summary keeps its cadence and asks the window only when one is due,
//! each tab's drain is told the time it begins, and a replaced library script
//! reloads at once on every pane running it.

use std::cell::Cell;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use quantick_chart::health_summary::WindowGeometry;
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::state::BarSpec;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_handlers::TabDirectory as _;
use quantick_control_handlers::layout::LayoutOwner as _;
use quantick_control_handlers::orderflow_settings::OrderflowSettingsOwner as _;
use quantick_control_handlers::workspace_book::WorkspaceOwner as _;
use quantick_drawings::presets::PresetStore;
use quantick_layers::LayerRegistry;
use quantick_paper::trading_lock::store::{DAY_FILE, HostedLock, RULES_FILE};
use quantick_session::canvas_model::CanvasModel;
use quantick_session::pane_stack::TabPane as _;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestPane, TestShell, TestTab, test_config};
use quantick_session::tab_core::Now;
use quantick_stores::config::AppConfig;
use quantick_stores::script_library::ScriptLibrary;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::layout_dialogs::{self, Effects, Intent, Model};
use quantick_ui_model::replay_browser::State as ReplayState;
use quantick_ui_model::script_editor_host::CompileResult;
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::arrangement::strip::StripSurface;
use quantick_workspace::book_upkeep::TabRecipeHost as _;
use quantick_workspace::canvas::{CanvasRect, PRIMARY_MONITOR, seat_slot};
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::lifetime::{ResourceError, WorkspaceId};

use super::WorkspaceRuntime;
use crate::arrangement_adapter::arrangement_adapter_tests::Chrome as ArrangementChrome;
use crate::health::HealthCounters;
use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::window_capture::WindowCapture;
use crate::workspace_bundle::CockpitHome;
use crate::workspace_owners::WorkspaceOwners;

quantick_test_support::scratch!();

/// Every cockpit file of this test, in its thread's scratch.
fn path(file: &str) -> std::path::PathBuf {
    thread_dir("workspace-runtime").join(file)
}
const HOME: CockpitHome = CockpitHome {
    stores: &[],
    path,
    home: || None,
    footprint_preset: || path("footprint-preset.toml"),
};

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

/// The window's own fields the owners borrow beside the runtime.
struct Lent {
    config: AppConfig,
    added_symbols: quantick_stores::symbols_file::AddedSymbols,
    presets: PresetStore,
    pane_ids: PaneIdAllocator,
    show_perf: bool,
    record_deals: Option<bool>,
    strip: StripSurface,
    replay: ReplayState,
    chart_settings: quantick_ui_model::chart_settings::State,
    popovers: quantick_ui_model::canvas_popovers::State,
    picker: quantick_ui_model::indicator_picker::State,
    editor: quantick_ui_model::script_editor::State,
    compilation: Option<(u64, Receiver<CompileResult>)>,
}

impl Lent {
    fn new(desk: &Desk) -> Self {
        // Past every pane id the desk's tabs hold.
        let mut pane_ids = PaneIdAllocator::new();
        (0..100).for_each(|_| _ = pane_ids.alloc());
        Self {
            config: test_config(),
            added_symbols: Default::default(),
            presets: PresetStore::load_from(desk.dir.join("presets.toml")),
            pane_ids,
            show_perf: false,
            record_deals: None,
            strip: StripSurface::default(),
            replay: ReplayState::default(),
            chart_settings: Default::default(),
            popovers: Default::default(),
            picker: Default::default(),
            editor: Default::default(),
            compilation: None,
        }
    }
}

impl Desk {
    fn new() -> Self {
        let dir = ScratchDir::new("workspace-runtime");
        let book = LayoutBook::starter(Vec::new());
        let layouts = LayoutStore::new(book, dir.join("layouts.toml"), false);
        let lock = HostedLock::open(dir.join(RULES_FILE), dir.join(DAY_FILE));
        let tab = tab_in(&dir, "first", 10);
        let opening = (dir.join("trades"), 60);
        let home = (HOME, WorkspaceBookStore::open_beside as fn(&_) -> _);
        let runtime = WorkspaceRuntime::new(tab, home, layouts, opening, lock, &test_config());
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

    /// The surface-free owners over this workspace and `lent`, with a
    /// recording chrome.
    fn owners<'a>(
        &'a mut self,
        lent: &'a mut Lent,
    ) -> WorkspaceOwners<'a, TestShell, ArrangementChrome> {
        WorkspaceOwners {
            runtime: &mut self.runtime,
            config: &mut lent.config,
            added_symbols: &mut lent.added_symbols,
            presets: &mut lent.presets,
            layers: LayerRegistry::default,
            spawn: |_, _, _, _| FakePort::default(),
            pane_ids: &mut lent.pane_ids,
            show_perf: &mut lent.show_perf,
            record_deals: &mut lent.record_deals,
            strip: &mut lent.strip,
            replay: &lent.replay,
            chart_settings: &mut lent.chart_settings,
            popovers: &lent.popovers,
            indicator_picker: &mut lent.picker,
            script_editor: &mut lent.editor,
            compilation: &mut lent.compilation,
            chrome: ArrangementChrome::default(),
        }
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

/// A window that counts how often its geometry was read.
#[derive(Default)]
struct Window(Cell<usize>);

impl WindowCapture for Window {
    fn geometry(&self) -> WindowGeometry {
        self.0.set(self.0.get() + 1);
        let (screen, client, scale, native_scale, zoom) = ([800.0, 600.0], None, 1.0, None, 1.0);
        WindowGeometry {
            screen,
            client,
            scale,
            native_scale,
            zoom,
        }
    }
    /// The runtime asks no capture of this window.
    fn request_capture(&self, _: crate::window_capture::CaptureTarget<'_>) {}
}

#[test]
fn summary_cadence_and_counter_reset_survive_disabled_logging() {
    let mut desk = Desk::new();
    let (mut health, window) = (HealthCounters::default(), Window::default());
    let initial = health.last_summary;
    health.trades_since_summary = 7;
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {
        let early = initial + Duration::from_millis(1999);
        health.maybe_emit_summary(early, &window, &mut desk.runtime);
        assert_eq!(health.last_summary, initial);
        assert_eq!(health.trades_since_summary, 7);
        assert_eq!(window.0.get(), 0, "no summary due, no window read");
        let due = initial + Duration::from_secs(2);
        health.maybe_emit_summary(due, &window, &mut desk.runtime);
        assert_eq!(health.last_summary, due);
        assert_eq!(health.trades_since_summary, 0);
        assert_eq!(window.0.get(), 1);
    });
}

/// The order-flow panel's owner resolves a tab among the workspace's own and
/// opens its panel only while the chrome saw the flow band painted, or while
/// the flow pane stands in its own OS window.
#[test]
fn the_panel_seat_opens_only_on_a_tab_showing_its_flow_band() {
    let mut desk = Desk::new();
    let (tab, mut lent) = (desk.runtime.tabs.active_id(), Lent::new(&desk));
    let mut owners = desk.owners(&mut lent);
    assert_eq!(
        (owners.tab_position(tab), owners.tab_id_at(0)),
        (Some(0), tab)
    );
    assert!(owners.panel_seat(tab + 1).is_err(), "a tab not open");
    let mut seat = owners.panel_seat(tab).unwrap();
    assert!(seat.flow_shown);
    assert!(seat.open(None).unwrap());
    owners.chrome.flow_band_hidden = true;
    let mut seat = owners.panel_seat(tab).unwrap();
    assert!(seat.open(None).is_err(), "no flow pane on screen, no panel");
    let canvas: &mut CanvasModel = &mut owners.runtime.tabs.by_id_mut(tab).unwrap().canvas;
    canvas.switch_layout(CanvasLayout::TimeAndFlow, 0, PaneSide::Flow);
    let flow = seat_slot(&canvas.state, &mut canvas.seats, None).unwrap();
    let area = CanvasRect::new(0.0, 0.0, 640.0, 420.0);
    canvas.state.pop_out(flow, PRIMARY_MONITOR, area).unwrap();
    let mut seat = owners.panel_seat(tab).unwrap();
    assert!(seat.open(None).is_ok(), "shown in its own OS window");
}

/// The book's upkeep reads the tab into a recipe and puts a recipe back:
/// a fold the recipe names reaches the tab's canvas and reads back from it.
#[test]
fn a_recipe_put_on_a_tab_reads_back_from_it() {
    let mut desk = Desk::new();
    let (tab, mut lent) = (desk.runtime.tabs.active_id(), Lent::new(&desk));
    let mut owners = desk.owners(&mut lent);
    assert_eq!(owners.recipe_tabs(), [tab]);
    assert_eq!(owners.recipe_tab_symbol(tab).as_deref(), Some("TESTUSDT"));
    let mut recipe = owners.live_recipe(tab).expect("an open tab");
    assert!(!recipe.context_collapsed);
    recipe.context_collapsed = true;
    owners.apply_recipe_canvas(tab, &recipe);
    let shown = owners.live_recipe(tab).expect("an open tab");
    assert!(shown.context_collapsed, "the fold reached the canvas");
    assert_eq!(owners.live_recipe(tab + 1), None, "a tab not open");
}

/// The book's owner closes a tab only when told to, hands the strip what it
/// let go, answers for tabs no longer open and writes the desk's autosave.
#[test]
fn the_book_owner_closes_a_tab_through_the_strip_and_writes_the_desk() {
    let mut desk = Desk::new();
    let plan = desk.runtime.tabs.plan_open();
    let second = tab_in(&desk.dir, "second", 20);
    desk.runtime.tabs.append(plan, second);
    let (first, other) = (desk.runtime.tabs.id_at(0), desk.runtime.tabs.id_at(1));
    let mut lent = Lent::new(&desk);
    let mut owners = desk.owners(&mut lent);
    assert!(owners.close_market_tab(other, false), "it would close");
    assert_eq!(owners.runtime.tabs.len(), 2, "asking closes nothing");
    assert!(owners.close_market_tab(other, true));
    assert_eq!(owners.chrome.closed, ["TESTUSDT"]);
    assert!(!owners.close_market_tab(other, true), "a tab not open");
    assert_eq!(owners.tab_symbols(&[first, other]), ["TESTUSDT"]);
    assert!(owners.persist_workspace_autosave(true).is_ok());
    assert!(owners.workspace_menu().is_some());
}

/// Prints stamped with the tick's start made a print that landed after it
/// read a negative delay, and every drain-time sample also counted the
/// frame and each earlier tab's drain.
/// A tab's drain is told the time it begins, and its ages are judged there.
#[test]
fn a_drain_stamps_its_prints_with_the_time_told_at_its_start_not_the_tick() {
    let mut desk = Desk::new();
    let tick_ms = 1_000_000;
    let tab = desk.runtime.active_tab_mut();
    tab.core.now.wall_ms = tick_ms;
    let print = quantick_engine::Trade {
        timestamp_ms: tick_ms + 20,
        ..quantick_session::tab::test_support::trade(1)
    };
    let batch = quantick_sources::feed_event::FeedEvent::LiveBatch(vec![print]);
    tab.port.events.push_back(batch);
    crate::metrics::pin_wall_clock(Some(tick_ms + 50));
    desk.runtime.drain_tabs(&test_config());
    crate::metrics::pin_wall_clock(None);

    let tab = desk.runtime.active_tab();
    assert_eq!(tab.core.now.wall_ms, tick_ms + 50, "told at drain begin");
    assert_eq!(
        tab.link.latest_trade_latency_ms,
        Some(30),
        "stamped at drain begin, never before the print"
    );
    assert_eq!(tab.tape_age_at(tab.core.now.wall_ms), Some(30));
}

/// The library script `line.js`, on the real engine, attached from the
/// library to the flow pane and one context pane.
fn line_on_two_panes(desk: &mut Desk) -> [PaneSide; 2] {
    let library = desk.dir.join("indicators");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("line.js"), "indicator(\"one\");\nplot(close, \"one\");\n").unwrap();
    let runtime = &mut desk.runtime;
    runtime.indicators.script_library = ScriptLibrary::open(&library);
    let index = runtime.indicators.script_library.index_of("line.js").unwrap();
    let (tab, at) = (runtime.tabs.active_id(), runtime.tabs.active_index());
    let sides = [PaneSide::Flow, PaneSide::Time(0)];
    for side in sides {
        let pane = runtime.tabs.runtime_mut(at).pane_mut(side);
        pane.indicator_worker = crate::indicator_worker::spawn();
        let (_, added) = runtime.indicators.add_library(&mut **pane, (tab, side), index).unwrap();
        runtime.indicators.watch_attachment(added.watch);
    }
    sides
}

/// The title each of `sides` shows once its worker has settled.
fn titles(desk: &mut Desk, sides: [PaneSide; 2]) -> Vec<String> {
    let at = desk.runtime.tabs.active_index();
    let tabs = &mut desk.runtime.tabs;
    (sides.into_iter())
        .map(|side| {
            let pane = tabs.runtime_mut(at).pane_mut(side);
            pane.indicator_worker.flush();
            pane.apply_indicator_events();
            let views = pane.indicators.all();
            assert_eq!(views.len(), 1, "{side:?}: one slot, never a second");
            views[0].descriptor.title.clone()
        })
        .collect()
}

/// Run is a replacing save: every pane running the script redraws the new
/// version in its own slot, and the file watcher does not reload it again.
#[test]
fn a_replaced_library_script_reloads_at_once_on_every_pane_running_it() {
    let mut desk = Desk::new();
    let sides = line_on_two_panes(&mut desk);
    assert_eq!(titles(&mut desk, sides), ["one", "one"]);
    let edited = "indicator(\"two\");\nplot(close * 2, \"two\");\n";
    crate::indicator_ops::write_library_script(&mut desk.runtime, "line.js", edited, true)
        .expect("replaces");
    assert_eq!(titles(&mut desk, sides), ["two", "two"], "reloaded in place");
    let later = Instant::now() + Duration::from_secs(5);
    assert!(
        desk.runtime.indicators.poll_script_files(later).is_empty(),
        "the write was seen; the watcher has nothing left to reload"
    );
}
