#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The workspace bundle adapter over session tabs on the test shell: its
//! chrome the arrangement tests' recording fake, its cockpit in this thread's
//! scratch. The file dialog's answers, an export that lands or fails, a file
//! that is not a workspace, and starred tools that leave in a bundle and come
//! back from it.

use std::borrow::BorrowMut as _;
use std::path::PathBuf;

use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::DrawingTool;
use quantick_drawings::presets::PresetStore as DrawingPresets;
use quantick_layers::LayerRegistry;
use quantick_platform::dialog::PendingDialog;
use quantick_session::tab::test_support::{FakePort, TestShell};
use quantick_stores::alerts::AlertRuntime;
use quantick_stores::config::{AppConfig, ProviderKind};
use quantick_stores::home::CockpitStore;
use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::symbols_file::AddedSymbols;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::layout_dialogs::Intent;
use quantick_ui_model::replay_browser::State as ReplayState;
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::workspace_commit::DeskWrite;

use super::{CockpitHome, WorkspaceBundleAdapter};
use crate::arrangement_adapter::arrangement_adapter_tests::{Chrome, Desk};
use crate::layout_adapter::LayoutChrome as _;
use crate::workspace_picker::WorkspacePick;
use crate::workspace_store::WorkspaceStore;

quantick_test_support::scratch!();

/// Every cockpit file of this test, in its thread's scratch.
fn path(file: &str) -> PathBuf {
    thread_dir("cockpit").join(file)
}
fn no_home() -> Option<PathBuf> {
    None
}
fn footprint_preset() -> PathBuf {
    path("footprint-preset.toml")
}
fn spawn(_: &AppConfig, _: ProviderKind, _: &str, _: &str) -> FakePort {
    FakePort::default()
}

const STORES: &[CockpitStore] = &quantick_ui_model::store_home::cockpit_stores(path);
const HOME: CockpitHome = CockpitHome {
    stores: STORES,
    path,
    home: no_home,
    footprint_preset,
};

/// The arrangement desk with its stores moved to where the bundle reads them,
/// and every other store a bundle carries.
struct Cockpit {
    desk: Desk,
    alerts: AlertRuntime,
    replay: ReplayState,
    added_symbols: AddedSymbols,
    drawing_presets: DrawingPresets,
    footprint_config: quantick_stores::footprint_config::FootprintConfig,
    chart_settings: quantick_ui_model::chart_settings::State,
}

impl Cockpit {
    fn new() -> Self {
        let mut desk = Desk::new();
        let paths = ResolvedStorePaths {
            symbols: path(quantick_stores::symbols_file::SYMBOLS_FILE),
            chart_layers: path(quantick_layers::LAYERS_FILE),
            footprint_settings: path(quantick_stores::footprint_config::SETTINGS_FILE),
            indicator_presets: path(quantick_stores::indicator_presets::PRESETS_FILE),
            ui_state: path(quantick_stores::ui_state::UI_STATE_FILE),
            bubble_assets: path(quantick_stores::bubble_assets::ASSETS_FILE),
        };
        let layouts = path(quantick_stores::layouts::LAYOUTS_FILE);
        let layouts = LayoutStore::new(LayoutBook::starter(Vec::new()), layouts, false);
        let book = path(quantick_stores::workspaces::WORKSPACES_FILE);
        let trades = desk.workspace.files.trades_dir().to_path_buf();
        let state = path(quantick_paper::state::STATE_FILE);
        desk.workspace = WorkspaceStore::new(paths, layouts, trades, state, |_| {
            WorkspaceBookStore::open_at(book)
        });
        Self {
            desk,
            alerts: AlertRuntime::open(path(quantick_stores::alerts::ALERTS_FILE), 0),
            replay: ReplayState::default(),
            added_symbols: AddedSymbols::default(),
            drawing_presets: DrawingPresets::load_from(path("drawing-presets.toml")),
            footprint_config: Default::default(),
            chart_settings: Default::default(),
        }
    }

    fn adapter(&mut self) -> WorkspaceBundleAdapter<'_, TestShell, &mut Chrome> {
        WorkspaceBundleAdapter {
            arrangement: self.desk.adapter(),
            alerts: &mut self.alerts,
            replay: &self.replay,
            added_symbols: &mut self.added_symbols,
            drawing_presets: &mut self.drawing_presets,
            footprint_config: &mut self.footprint_config,
            chart_settings: &mut self.chart_settings,
            home: HOME,
            spawn,
            layers: LayerRegistry::default,
        }
    }

    /// A workspace dialog in flight for `pick`, answered through the sender.
    fn pending_picker(&mut self, pick: WorkspacePick) -> std::sync::mpsc::Sender<Option<PathBuf>> {
        let (sender, dialog) = PendingDialog::channel();
        self.desk.workspace.picker_mut().hold(pick, dialog);
        sender
    }

    fn save_desk(&mut self) -> bool {
        let replay = &self.replay;
        (self.desk.adapter()).commit_desk(replay, DeskWrite::Save("test"))
    }

    fn star(&mut self, tools: &[&str]) {
        let tools = tools.iter().map(|id| DrawingTool::by_id(id).unwrap());
        self.desk.chrome.rail_state.favorites = tools.collect();
    }
}

/// A dialog that closed without an answer is cleared and said once.
#[test]
fn a_lost_picker_clears_and_reports_once() {
    let mut cockpit = Cockpit::new();
    drop(cockpit.pending_picker(WorkspacePick::Import));
    cockpit.adapter().poll_picker();
    assert!(!cockpit.desk.workspace.picker_open());
    assert_eq!(
        cockpit.desk.chrome.notes,
        ["The file chooser could not open — see the log. Try again."]
    );
    cockpit.adapter().poll_picker();
    assert_eq!(cockpit.desk.chrome.notes.len(), 1, "said once");
}

/// An export the trader chose a file for is written, and the file joins the
/// recent list, in memory and on disk.
#[test]
fn a_chosen_export_writes_and_visits() {
    let mut cockpit = Cockpit::new();
    let output = ScratchFile::new("bundle-picker-export", "chosen.qws.toml");
    let sender = cockpit.pending_picker(WorkspacePick::Export);
    sender.send(Some(output.to_path_buf())).unwrap();
    cockpit.adapter().poll_picker();
    let files = &cockpit.desk.workspace.files;
    assert!(!cockpit.desk.workspace.picker_open());
    assert!(output.is_file());
    assert_eq!(
        files.session().recent(),
        [output.to_string_lossy().into_owned()]
    );
    assert_eq!(files.recent_on_disk(), [output.to_path_buf()]);
    let note = cockpit.desk.chrome.notes.last().unwrap();
    assert!(note.starts_with("Workspace exported to "), "{note}");
}

/// An export that cannot be written is said, and never joins the recent list.
#[test]
fn a_failed_export_does_not_visit() {
    let mut cockpit = Cockpit::new();
    let output = ScratchDir::new("bundle-export-directory");
    cockpit.adapter().export_workspace_to(&output);
    let files = &cockpit.desk.workspace.files;
    assert!(files.session().recent().is_empty());
    assert!(files.recent_on_disk().is_empty());
    assert!(output.is_dir());
    let note = cockpit.desk.chrome.notes.last().unwrap();
    assert!(note.starts_with("Workspace not exported — "), "{note}");
}

/// The all-or-nothing rule: a file that is not a workspace restores nothing.
#[test]
fn opening_a_file_that_is_not_a_workspace_changes_nothing() {
    let mut cockpit = Cockpit::new();
    let file = ScratchFile::new("bad-bundle", "workspace.qws.toml");
    std::fs::write(&file, "version = 99\nname = \"from tomorrow\"\n").unwrap();
    cockpit.adapter().import_workspace_from(&file);
    assert_eq!(cockpit.desk.chrome.favorites, None, "no rail restored");
    assert_eq!(cockpit.desk.chrome.dock, None, "no dock restored");
    assert_eq!(cockpit.desk.tabs.len(), 1);
}

/// A desk save records the tools the rail stars, read off the chrome.
#[test]
fn a_desk_save_records_the_starred_tools_the_chrome_shows() {
    let mut cockpit = Cockpit::new();
    cockpit.star(&["measure"]);
    assert!(cockpit.save_desk(), "the desk reached the disk");
    let saved = quantick_stores::ui_state::load(cockpit.desk.workspace.files.ui_state_path());
    assert_eq!(saved.favorite_tools, ["measure"]);
}

/// A cockpit exported, changed and opened again stars on the rail what it
/// starred when it left, through the chrome a startup restore uses, and drops
/// the rename box and the delete prompt of the layouts it replaced.
#[test]
fn an_exported_cockpit_stars_its_tools_again_when_it_is_opened() {
    let mut cockpit = Cockpit::new();
    cockpit.star(&["measure"]);
    let file = ScratchFile::new("bundle-round-trip", "workspace.qws.toml");
    cockpit.adapter().export_workspace_to(&file);
    assert!(file.is_file(), "the export reached the disk");

    cockpit.star(&[]);
    assert!(cockpit.save_desk());
    let layout = cockpit.desk.workspace.files.layouts().book().active_id();
    let chrome = &mut cockpit.desk.chrome;
    chrome.layout_dialog(Intent::BeginRename {
        tab: 1,
        pane: PaneSide::Flow,
        layout,
        name: "draft".to_owned(),
    });
    chrome.layout_dialog(Intent::RequestDelete {
        layout,
        exists: true,
    });
    assert!(chrome.dialogs.rename().is_some());
    assert_eq!(chrome.dialogs.pending_delete(), Some(layout));
    cockpit.adapter().import_workspace_from(&file);
    assert!(cockpit.desk.chrome.dialogs.rename().is_none());
    assert_eq!(cockpit.desk.chrome.dialogs.pending_delete(), None);
    assert_eq!(
        cockpit.desk.chrome.favorites.as_deref(),
        Some(&["measure".to_owned()][..]),
        "the starred tool came back"
    );
}

/// Opening a workspace file closes every tab, so it waits for what the broker
/// holds on one.
#[test]
fn opening_a_workspace_is_refused_while_the_broker_holds_something() {
    use quantick_paper::fake_broker::{TradeMode, broker};
    let mut cockpit = Cockpit::new();
    let file = ScratchFile::new("bundle-held", "workspace.qws.toml");
    cockpit.adapter().export_workspace_to(&file);
    let tab = cockpit.desk.tabs.runtime_mut(0);
    let account: &mut quantick_paper::PaperAccount = tab.paper.account_mut().borrow_mut();
    account.attach_broker(broker(TradeMode::Demo).0);
    account.seed(&quantick_session::tab::test_support::trade(1));
    let entry = quantick_trading::OrderIntent::market(quantick_engine::Side::Buy, 1.into());
    let sent = account.venue_mut().submit(entry);
    account.handle_events(sent);
    let why = account.leave_block().expect("an order is on its way");
    let id = cockpit.desk.tabs.id_at(0);
    cockpit.adapter().import_workspace_from(&file);
    assert_eq!(cockpit.desk.chrome.notes.last(), Some(&why));
    assert_eq!(cockpit.desk.tabs.id_at(0), id, "the tab stands");
}
