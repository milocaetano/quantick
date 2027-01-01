#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The workspace runtime over session tabs on the test shell: a captured
//! indicator target is refused once its workspace, tab, pane or slot is gone,
//! whatever has focus, and a reordered context pane never retargets it. Its
//! health summary keeps its cadence and asks the window only when one is due,
//! and each tab's drain is told the time it begins.

use std::borrow::BorrowMut as _;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use quantick_chart::health_summary::WindowGeometry;
use quantick_chart::indicator_registry::TabSlot;
use quantick_chart::indicator_session::SlotId;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_handlers::TabDirectory as _;
use quantick_control_handlers::desk::row_by_hand;
use quantick_control_handlers::layout::LayoutOwner as _;
use quantick_control_handlers::orderflow_settings::OrderflowSettingsOwner as _;
use quantick_control_handlers::settings::SettingsOwner as _;
use quantick_control_handlers::workspace_book::WorkspaceOwner as _;
use quantick_control_wire::settings_sections::{
    SettingRow, SettingSwitch, SettingsAct, SettingsResult, SettingsSetInput,
};
use quantick_drawings::presets::PresetStore;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_layers::{ChartLayer, LayerRegistry, apply_states};
use quantick_paper::route::Route;
use quantick_paper::trading_lock::Answer;
use quantick_paper::trading_lock::store::{DAY_FILE, HostedLock, RECORD_FILE, RULES_FILE};
use quantick_session::canvas_model::CanvasModel;
use quantick_session::lock_watch::LockWatch;
use quantick_session::lock_watch::saved::WatchedLocks;
use quantick_session::pane_stack::TabPane as _;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestPane, TestShell, TestTab, test_config};
use quantick_session::tab_core::Now;
use quantick_stores::config::AppConfig;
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
use quantick_workspace::workspace_commit::DeskWrite;

use super::{ExitStep, PluginRoute, WorkspaceRuntime};
use crate::arrangement_adapter::arrangement_adapter_tests::Chrome as ArrangementChrome;
use crate::health::HealthCounters;
use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::window_capture::WindowCapture;
use crate::workspace_bundle::CockpitHome;
use crate::workspace_owners::WorkspaceOwners;

#[path = "workspace_runtime_tests/cutoff_script_tests.rs"]
mod cutoff_script_tests;
#[path = "workspace_runtime_tests/ended_feed_tests.rs"]
mod ended_feed_tests;
#[path = "workspace_runtime_tests/entry_risk_script_tests.rs"]
mod entry_risk_script_tests;
#[path = "workspace_runtime_tests/lock_calls_tests.rs"]
mod lock_calls_tests;
#[path = "workspace_runtime_tests/lock_count_tests.rs"]
mod lock_count_tests;
#[path = "workspace_runtime_tests/lock_watch_tests.rs"]
mod lock_watch_tests;
#[path = "workspace_runtime_tests/plugin_panel_tests.rs"]
mod plugin_panel_tests;
#[path = "workspace_runtime_tests/price_decimals_tests.rs"]
mod price_decimals_tests;
#[path = "workspace_runtime_tests/replay_lock_tests.rs"]
mod replay_lock_tests;
#[path = "workspace_runtime_tests/script_library_contract_tests.rs"]
mod script_library_contract_tests;
#[path = "workspace_runtime_tests/script_replace_tests.rs"]
mod script_replace_tests;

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
    let mut tab = Tab::new(first, feed, symbol, TICK.of(50), port, dir.join(name), now);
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
    record_deals: Option<bool>,
    strip: StripSurface,
    replay: ReplayState,
    replay_io: crate::replay_desk::ReplayIo,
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
            record_deals: None,
            strip: StripSurface::default(),
            replay: ReplayState::default(),
            replay_io: Default::default(),
            chart_settings: Default::default(),
            popovers: Default::default(),
            picker: Default::default(),
            editor: Default::default(),
            compilation: None,
        }
    }
}

/// A workspace over what `dir` holds.
fn runtime_in(dir: &ScratchDir) -> WorkspaceRuntime<TestShell> {
    let book = LayoutBook::starter(Vec::new());
    let layouts = LayoutStore::new(book, dir.join("layouts.toml"), false);
    let lock = HostedLock::open(dir.join(RULES_FILE), dir.join(DAY_FILE));
    let tab = tab_in(dir, "first", 10);
    let opening = (dir.join("trades"), 60);
    let home = (HOME, WorkspaceBookStore::open_beside as fn(&_) -> _);
    let mut runtime = WorkspaceRuntime::new(tab, home, layouts, opening, lock, &test_config());
    // A minute ahead of the engine's clock, so a busy machine makes no
    // watched lock late.
    runtime.watched_locks = WatchedLocks::new(
        LockWatch::new(crate::scripts::lock_script_runtime(), || {
            Instant::now() + Duration::from_secs(60)
        }),
        crate::scripts::lock_hint_runtime(),
    );
    runtime
}

impl Desk {
    fn new() -> Self {
        let dir = ScratchDir::new("workspace-runtime");
        Self {
            runtime: runtime_in(&dir),
            dir,
            chrome: Chrome::default(),
        }
    }

    /// An operator's script on the active tab's `side` pane, its view born.
    fn attach(&mut self, side: PaneSide) -> TabSlot {
        let runtime = &mut self.runtime;
        let (tab, index) = (runtime.tabs.active_id(), runtime.tabs.active_index());
        let pane = runtime.tabs.runtime_mut(index).pane_mut(side);
        let text = "indicator(\"owned\");\nplot(close[0], \"close\");".to_owned();
        let registry = &mut runtime.indicators.registry;
        let attached =
            registry.attach_script(&mut **pane, (tab, side), "owned.js".into(), text, true);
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
            spawn: |_, _, _| FakePort::default(),
            pane_ids: &mut lent.pane_ids,
            record_deals: &mut lent.record_deals,
            strip: &mut lent.strip,
            replay: &mut lent.replay,
            replay_io: &mut lent.replay_io,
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

/// The switches a landing recipe moves are no hand's flip, so they are not
/// filed for every chart; one flipped by hand just before still is.
#[test]
fn a_landing_recipe_files_no_layer_as_the_traders_choice() {
    let mut desk = Desk::new();
    let (tab, mut lent) = (desk.runtime.tabs.active_id(), Lent::new(&desk));
    let recipe = (desk.owners(&mut lent).live_recipe(tab)).expect("an open tab");
    let runtime = &mut desk.runtime;
    let pane = &mut runtime.tabs.by_id_mut(tab).unwrap().flow_pane;
    let was = pane.layer_read().states(&runtime.style)[&ChartLayer::Crosshair];
    let flip = |layer, on| BTreeMap::from([(layer, on)]);
    apply_states(&mut pane.layer_write(), &flip(ChartLayer::Crosshair, !was));
    let baseline = pane.layer_read().mask(&runtime.style);
    runtime
        .workspace
        .files
        .layers_mut()
        .rebaseline(tab, baseline);
    apply_states(&mut pane.layer_write(), &flip(ChartLayer::Drawings, false));

    desk.owners(&mut lent).apply_recipe_switches(tab, &recipe);

    let runtime = &mut desk.runtime;
    let pane = &runtime.tabs.by_id(tab).unwrap().flow_pane;
    let shown = pane.layer_read().states(&runtime.style);
    assert_eq!(shown[&ChartLayer::Crosshair], was, "the recipe landed");
    let mask = pane.layer_read().mask(&runtime.style);
    let layers = LayerRegistry::default();
    let slot = (layers.layers().iter()).position(|layer| *layer == ChartLayer::Drawings);
    let by_hand = runtime.workspace.files.layers_mut().observe(tab, mask);
    assert_eq!(
        by_hand,
        slot.map(|slot| 1_u32 << slot),
        "only the hand's flip"
    );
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

/// Every row of the Settings switch table, and nothing else, gives its switch
/// a page row, a name `settings.set` takes and answers, and a saved value.
#[test]
fn a_table_row_alone_puts_a_switch_on_its_page_its_call_and_the_saved_desk() {
    for switch in SettingSwitch::ALL {
        let (id, row) = (switch.id(), switch.row());
        let on = !row.default;
        let rows = row.section.rows();
        assert!(rows.contains(&SettingRow::Switch(switch)), "{id}: page");

        let mut desk = Desk::new();
        let mut lent = Lent::new(&desk);
        let mut owners = desk.owners(&mut lent);
        assert_eq!(owners.readings().switches.on(switch), row.default, "{id}");
        let call = row_by_hand(SettingsAct::Switch(switch, on));
        assert_eq!(call.input, serde_json::json!({ id: on }), "{id}: call");
        let input: SettingsSetInput = serde_json::from_value(call.input).unwrap();
        for (switch, on) in input.switches() {
            owners.settle(SettingsAct::Switch(switch, on));
        }
        let shown = owners.readings();
        for other in SettingSwitch::ALL {
            let moved = shown.switches.on(other) != other.row().default;
            assert_eq!(moved, other == switch, "{id} moved {}", other.id());
        }
        let answer = serde_json::to_value(SettingsResult::from(shown)).unwrap();
        assert_eq!(answer[id], on, "{id}: answer");

        assert!(owners.commit_desk(DeskWrite::Save("test")), "{id}: save");
        let file = path(quantick_stores::ui_state::UI_STATE_FILE);
        let chrome = quantick_stores::ui_state::load(&file).chrome.unwrap();
        let mut desk = Desk::new();
        let mut lent = Lent::new(&desk);
        let mut owners = desk.owners(&mut lent);
        owners.arrangement().restore_chrome(&chrome);
        assert_eq!(owners.readings().switches, shown.switches, "{id}: restore");
    }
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

/// After a stall the prints that waited may order a flatten: the broker knows
/// the time now by the first of them, or the close would leave expired.
#[test]
fn a_drain_tells_the_broker_the_time_before_the_prints_that_waited() {
    use quantick_paper::fake_broker::{TradeMode, broker};
    let mut desk = Desk::new();
    let (venue, script) = broker(TradeMode::Demo);
    let tab = desk.runtime.active_tab_mut();
    let account: &mut quantick_paper::PaperAccount = tab.paper.account_mut().borrow_mut();
    account.attach_broker(venue);
    let restored = 21 * 60_000;
    for id in 1..=2 {
        let print = quantick_session::tab::test_support::trade(id);
        let live = quantick_sources::feed_event::FeedEvent::Live(print);
        tab.port.events.push_back(live);
    }
    crate::metrics::pin_wall_clock(Some(restored));
    desk.runtime.drain_tabs(&test_config());
    crate::metrics::pin_wall_clock(None);
    assert_eq!(script.borrow().prints_at, [Some(restored); 2]);
}

/// A saved day that could not be opened at the start is read again beside the
/// frames and joins the day; the frames never write over it.
#[test]
fn a_lock_day_that_opens_late_is_read_beside_the_frames() {
    let mut desk = Desk::new();
    desk.runtime.drain_tabs(&test_config());
    let handle = &desk.runtime.lock.handle;
    handle.trip_day().expect("a day is told");
    desk.runtime.lock.save();
    // As an older build leaves it: the day file alone knows the lock.
    std::fs::remove_file(desk.dir.join(RECORD_FILE)).unwrap();
    let (day, hidden) = (desk.dir.join(DAY_FILE), desk.dir.join("hidden.toml"));
    std::fs::rename(&day, &hidden).unwrap();
    std::fs::create_dir(&day).unwrap();
    desk.runtime.lock = HostedLock::open(desk.dir.join(RULES_FILE), day.clone());
    let unread = |desk: &Desk| desk.runtime.lock.handle.report().day_unread.is_some();
    assert!(unread(&desk));
    std::fs::remove_dir(&day).unwrap();
    std::fs::rename(&hidden, &day).unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    while unread(&desk) {
        assert!(Instant::now() < deadline, "never read again");
        desk.runtime.drain_tabs(&test_config());
        std::thread::yield_now();
    }
    let refused = desk.runtime.lock.handle.judge(Route::Sim, None);
    assert!(matches!(refused, Answer::Refuse(_)), "the kill switch");
}

/// The feeds' families reach the lock with the frame that tells its day.
#[test]
fn a_family_a_feed_declares_reaches_the_lock_with_the_first_frame() {
    let mut desk = Desk::new();
    let mut config = test_config();
    let feed = &mut config.feeds[0];
    feed.symbols.push("WINFUT".to_owned());
    feed.asset_families.push("WIN*".to_owned());
    let text = "[assets.WINFUT]\nenabled = false\n";
    std::fs::write(desk.dir.join(RULES_FILE), text).unwrap();
    desk.runtime.lock = HostedLock::open(desk.dir.join(RULES_FILE), desk.dir.join(DAY_FILE));
    desk.runtime.drain_tabs(&config);
    let named = desk.runtime.lock.handle.report().moved_sections;
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].use_instead, "WIN*");
}

/// Something open at the broker keeps the tab open and on its asset, and the
/// tab says why.
#[test]
fn a_tab_the_broker_holds_neither_closes_nor_changes_its_market() {
    use quantick_paper::fake_broker::{TradeMode, broker};
    use quantick_session::tab_core::source::{SourceOutcome, SourceRefusal};
    let mut desk = Desk::new();
    let tab = desk.runtime.active_tab_mut();
    let was = tab.core.active.clone();
    let account: &mut quantick_paper::PaperAccount = tab.paper.account_mut().borrow_mut();
    account.attach_broker(broker(TradeMode::Demo).0);
    account.seed(&quantick_session::tab::test_support::trade(1));
    let entry = quantick_trading::OrderIntent::market(quantick_engine::Side::Buy, 1.into());
    let sent = account.venue_mut().submit(entry);
    account.handle_events(sent);
    let why = account.leave_block().expect("an order is on its way");

    tab.core.select("binance", "ETHUSDT");
    let refused = SourceOutcome::Refused(SourceRefusal::BrokerHolds);
    assert_eq!(tab.maybe_switch_feed(&test_config()), refused);
    assert_eq!(tab.paper.take_toast(), Some(why.clone()));
    let selected = (tab.core.feed_id.clone(), tab.core.symbol.clone());
    assert_eq!((selected, &tab.core.active), (was.clone(), &was));

    let id = desk.runtime.tabs.id_at(0);
    let mut lent = Lent::new(&desk);
    assert_eq!(desk.owners(&mut lent).tab_leave_block(id), Some(why));
}

#[test]
fn the_exit_waits_shows_an_unsent_exit_once_and_gives_up_in_time() {
    let mut route = PluginRoute::default();
    assert_eq!(route.step(0, false, false, false), ExitStep::Wait);
    assert_eq!(route.step(29_999, false, false, false), ExitStep::Wait);
    let gave_up = route.step(30_000, false, false, false);
    assert_eq!(gave_up, ExitStep::Leave, "gave up");

    let mut route = PluginRoute::default();
    assert_eq!(route.step(0, true, true, false), ExitStep::Show);
    assert!(route.keeps_open(), "the close already asked for");
    assert!(!route.keeps_open(), "the next one is the trader's");
    assert!(!route.stops_for("a stop", 1, false), "disconnected: leave");
    assert_eq!(route.step(1, true, true, false), ExitStep::Leave, "told");
    let clean = PluginRoute::default().step(0, true, false, false);
    assert_eq!(clean, ExitStep::Leave);
}

#[test]
fn a_close_is_held_once_for_the_same_words_within_a_minute() {
    let mut route = PluginRoute::default();
    assert!(route.stops_for("a", 0, false));
    assert!(route.keeps_open(), "the close already asked for");
    assert!(!route.keeps_open(), "the next one is the trader's");
    assert!(!route.stops_for("a", 59_999, false), "said: leave");
    assert!(route.stops_for("a", 60_000, false), "a minute later");
    assert!(route.stops_for("b", 60_001, false), "other words");
    assert!(!route.stops_for("a", 60_002, false), "words that come back");
    assert!(route.stops_for("a", 0, false), "a clock set back");
}

#[test]
fn a_close_held_after_a_question_swallows_no_later_one() {
    let mut route = PluginRoute::default();
    assert!(route.stops_for("a", 0, true));
    assert!(!route.keeps_open(), "no close is queued");
    assert_eq!(route.step(0, true, true, true), ExitStep::Show);
    assert!(!route.keeps_open(), "nor after an unsent exit");
}

/// Changing the broker changes whose `allow_agent_orders` holds. Nothing is
/// connected: MetaTrader's port is taken, so no venue is built and no bridge
/// is started.
#[test]
fn an_agent_s_permission_follows_the_chosen_broker() {
    use quantick_paper::route::{Actor, Leave, Refusal, Route, RoutePress, RouteRequest};
    use quantick_sources::config::PluginVenueSettings;

    let mut desk = Desk::new();
    let mut config = test_config();
    config.broker.metatrader.enabled = true;
    let taken_port = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    config.broker.metatrader.exec_port = taken_port.local_addr().expect("bound").port();
    let plugin = PluginVenueSettings {
        enabled: true,
        allow_agent_orders: true,
        ..PluginVenueSettings::default()
    };
    let id = "example-broker".to_owned();
    config.broker.plugins.insert(id, plugin);
    desk.runtime.reopen_broker(&config);
    let flatten = RouteRequest::new(Route::Sim, Actor::Agent, Some(Leave::FlattenFirst));
    let refused = desk.runtime.route(&config).request(flatten);
    assert_eq!(refused, Err(Refusal::AgentOrdersOff), "MetaTrader's word");
    desk.runtime.route(&config).press(RoutePress::SwitchBroker);
    desk.runtime.follow_switch(&config);
    let taken = desk.runtime.route(&config).request(flatten);
    assert_eq!(taken, Ok(()), "the plugin's word");
}

thread_local! {
    static KEPT_HOME: std::cell::RefCell<std::path::PathBuf> = std::cell::RefCell::default();
}

fn kept_home(name: &str) -> std::path::PathBuf {
    KEPT_HOME.with_borrow(|home| home.join(name))
}

#[test]
fn a_kill_switch_file_left_there_brings_the_plugin_s_session_up_halted() {
    use quantick_sources::config::{PluginVenueSettings, VenueGrant};

    let dir = crate::scratch::ScratchDir::new("kept-halt-wiring");
    KEPT_HOME.set(dir.path().to_path_buf());
    let mut config = test_config();
    let plugin = PluginVenueSettings {
        enabled: true,
        ..PluginVenueSettings::default()
    };
    config
        .broker
        .plugins
        .insert("example-broker".to_owned(), plugin);
    let chosen = Some(VenueGrant::Plugin("example-broker".to_owned()));
    let account = quantick_paper::PaperAccount::with_trades_dir(dir.path().join("trades"));
    let notice = || {
        let session = super::broker_session(&config, chosen.as_ref(), kept_home);
        session.kill_notice(&account, &[&account])
    };
    assert_eq!(notice(), None, "no file, no halt");

    std::fs::write(
        dir.path().join("plugin-kill-switch.halt"),
        "version = 1\naccounts = []\n",
    )
    .expect("written");
    let on = notice().expect("halted");
    assert!(on.sentence.contains("earlier run"), "{}", on.sentence);
}
