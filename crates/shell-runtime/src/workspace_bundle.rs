//! Workspace bundle file actions: the shell's side of [`bundle_desk`]. The
//! headless sequence owns the order of every save, flush, reload and note;
//! this adapter executes each step over the stores and the arrangement, and
//! reaches the window's painted surfaces only through [`ArrangementChrome`].
//! Where the cockpit lives, the feed a restored tab opens on and the layers
//! the painters register are the shell's, injected.

use std::borrow::Borrow as _;
use std::path::{Path, PathBuf};

use quantick_drawings::presets::PresetStore as DrawingPresets;
use quantick_layers::LayerRegistry;
use quantick_orderflow::ConfigDoor;
use quantick_platform::dialog::DialogAnswer;
use quantick_session::pane_layers::FlowLayers;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::alerts::AlertRuntime;
use quantick_stores::bundle_desk::{self, CockpitDesk, ReloadStep};
use quantick_stores::candle_settings::CandleSettings;
use quantick_stores::config::{AppConfig, ProviderKind};
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::footprint_presets::PresetStore as FootprintPresets;
use quantick_stores::home::CockpitStore;
use quantick_stores::symbols_file::{self, AddedSymbols};
use quantick_stores::ui_state;
use quantick_ui_model::Model as _;
use quantick_ui_model::chart_settings::{self as chart_settings, Intent};
use quantick_ui_model::replay_browser::State as ReplayState;
use quantick_workspace::workspace_commit::DeskWrite;

use crate::arrangement_adapter::{ArrangementAdapter, ArrangementChrome};
use crate::metrics::{instant_now, wall_clock_ms};
use crate::workspace_picker::WorkspacePick;

/// Where this run's cockpit lives, injected by the shell, which owns a test
/// build's scratch: no path here is compiled in.
#[derive(Clone, Copy)]
pub struct CockpitHome {
    /// Every cockpit store, each resolved by [`Self::path`].
    pub stores: &'static [CockpitStore],
    /// Where a cockpit store's file lives this run.
    pub path: fn(&str) -> PathBuf,
    /// The cockpit home, when this run has one.
    pub home: fn() -> Option<PathBuf>,
    /// The footprint preset a reloaded footprint setup is read over.
    pub footprint_preset: fn() -> PathBuf,
}

/// Start the feed a restored tab opens on: the shell that owns the feed host.
pub type SpawnFeed<S> = fn(&AppConfig, ProviderKind, &str, &str) -> <S as TabShell>::Handle;

/// The workspace file owner: the arrangement, the stores a bundle carries and
/// the chrome they speak for. No application root is reachable.
pub struct WorkspaceBundleAdapter<'a, S: TabShell + 'static, C: ArrangementChrome<S>> {
    /// The tab strip and chrome ports an import restores, borrowed once.
    pub arrangement: ArrangementAdapter<'a, S, C>,
    pub alerts: &'a mut AlertRuntime,
    /// The replay browser's standing pick, which a desk save records.
    pub replay: &'a ReplayState,
    pub added_symbols: &'a mut AddedSymbols,
    pub drawing_presets: &'a mut DrawingPresets,
    pub footprint_config: &'a mut FootprintConfig,
    pub chart_settings: &'a mut chart_settings::State,
    pub home: CockpitHome,
    pub spawn: SpawnFeed<S>,
    /// The layers the shell's painters register.
    pub layers: fn() -> LayerRegistry,
}

impl<S: TabShell + 'static, C: ArrangementChrome<S>> WorkspaceBundleAdapter<'_, S, C>
where
    S::Flow: FlowLayers + ConfigDoor,
{
    /// Route the file dialog's answer: a chosen path runs the intent the
    /// dialog was opened for, a lost dialog is reported once.
    pub fn poll_picker(&mut self) {
        match self.arrangement.workspace.picker_mut().poll() {
            None | Some((_, DialogAnswer::Cancelled)) => {}
            Some((_, DialogAnswer::Lost)) => {
                tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                    event_code = "WORKSPACE_PICKER_LOST", action = "picker_reset",
                    "the file dialog closed without an answer");
                self.note(quantick_stores::bundle::PICKER_LOST_NOTE.to_owned());
            }
            Some((WorkspacePick::Export, DialogAnswer::Chosen(path))) => {
                self.export_workspace_to(&path)
            }
            Some((WorkspacePick::Import, DialogAnswer::Chosen(path))) => {
                self.import_workspace_from(&path)
            }
        }
    }
    /// Export the whole cockpit to one file; [`bundle_desk::export`] owns
    /// the order.
    pub fn export_workspace_to(&mut self, path: &Path) {
        let stores = self.home.stores;
        bundle_desk::export(self, path, stores, &quantick_stores::bundle::live_paths);
    }

    /// Open a workspace file over the live cockpit; [`bundle_desk::import`]
    /// owns the order. Refused while a tab has something open at the broker:
    /// the import closes every tab.
    pub fn import_workspace_from(&mut self, path: &Path) {
        let held = (self.arrangement.tabs.iter())
            .find_map(|tab| tab.paper.account().borrow().leave_block());
        if let Some(why) = held {
            self.note(why);
            return;
        }
        let stores = self.home.stores;
        bundle_desk::import(self, path, stores, &quantick_stores::bundle::live_paths);
    }

    /// Show the trader where the cockpit is kept, and open it.
    ///
    /// The answer to "where does this thing save my setup?" — which, before
    /// the durable home, had no single answer at all.
    pub fn reveal_cockpit_home(&mut self) {
        let home = (self.home.home)();
        let note = quantick_stores::bundle::cockpit_home_note(home.as_deref());
        self.note(note);
        let Some(home) = home else { return };
        // The journal panel's opener, not a second copy of the platform
        // table: two of them means the next fix lands on one and misses the
        // other. Best effort — the path is on the status line either way, so
        // a system with no file manager still answers the question.
        quantick_platform::folders::reveal(&home);
    }
}

/// Read the chart settings window's preset banks back from where `path`
/// resolves them: at host entry, and after an import wrote them.
pub fn reload_chart_settings(state: &mut chart_settings::State, path: fn(&str) -> PathBuf) {
    let footprint =
        || FootprintPresets::load(&path(quantick_stores::footprint_presets::PRESETS_FILE));
    if let Some(candles) = &mut state.candles {
        candles.reload_presets();
        state.footprint_presets = footprint();
        chart_settings::Model::update(state, Intent::StoresChanged);
    } else {
        let candles = CandleSettings::open(path(quantick_stores::candle_presets::PRESETS_FILE));
        let footprint = footprint();
        chart_settings::Model::update(state, Intent::Loaded { candles, footprint });
    }
}

/// Each step executed with the loader or writer the shell already had, so an
/// imported cockpit is restored by exactly the code that restores one at
/// startup — a second, import-only restore path is how the two would drift.
impl<S: TabShell + 'static, C: ArrangementChrome<S>> CockpitDesk
    for WorkspaceBundleAdapter<'_, S, C>
where
    S::Flow: FlowLayers + ConfigDoor,
{
    fn save_workspace(&mut self, reason: &'static str) {
        let _ = (self.arrangement).commit_desk(self.replay, DeskWrite::Save(reason));
    }
    fn flush_layouts(&mut self) {
        self.arrangement.layout().flush_layouts();
    }
    fn flush_stores(&mut self) -> String {
        let _ = self.alerts.flush();
        let adapter = &mut self.arrangement;
        let (tabs, active) = (&*adapter.tabs, adapter.tabs.active_index());
        let read = tabs[active].flow_pane.layer_read();
        let files = &mut adapter.workspace.files;
        read.maintain(files, tabs.id_at(active), adapter.style);
        adapter.tabs.iter_mut().for_each(Tab::sync_asset_bubbles);
        let assets = adapter.workspace.files.bubble_assets();
        let unsaved = assets.borrow_mut().write_now();
        let views = adapter.tabs.iter().filter_map(|tab| tab.tape().asset());
        quantick_stores::bubble_asset_store::export_caveat(unsaved, views)
    }
    fn reload(&mut self, step: ReloadStep, imported: &[&str]) {
        let files = &mut self.arrangement.workspace.files;
        match step {
            ReloadStep::Alerts => {
                let _ = self.alerts.reload(wall_clock_ms());
            }
            ReloadStep::Symbols => *self.added_symbols = symbols_file::load(files.symbols_path()),
            ReloadStep::DrawingPresets => {
                let file = (self.home.path)(quantick_drawings::presets::PRESETS_FILE);
                *self.drawing_presets = DrawingPresets::load_from(file);
            }
            ReloadStep::Footprint => {
                let file = files.footprint_settings_path();
                let preset = (self.home.footprint_preset)();
                *self.footprint_config = quantick_stores::footprint_config::load(file, &preset);
            }
            ReloadStep::ChartSettings => reload_chart_settings(self.chart_settings, self.home.path),
            ReloadStep::IndicatorPresets => {
                let file = files.indicator_presets_path();
                self.arrangement.indicators.indicator_presets =
                    quantick_stores::indicator_presets::PresetStore::load(file);
            }
            ReloadStep::Book => files.book_mut().reload(),
            ReloadStep::Tabs => {
                let workspace = ui_state::restore(
                    ui_state::load(files.ui_state_path()),
                    self.arrangement.config,
                    quantick_workspace::canvas_layout::clamp_pane_fraction,
                );
                self.arrangement.restore_workspace(workspace, self.spawn);
            }
            ReloadStep::ChartLayers => {
                let (tabs, style) = (&mut *self.arrangement.tabs, &mut *self.arrangement.style);
                let (active, registry) = (tabs.active_index(), (self.layers)());
                quantick_session::tab_layers::restore(files, tabs, active, style, &registry);
            }
            // Every open tab wears the imported settings of its asset, so its
            // next edit files over them rather than over what it showed before.
            ReloadStep::BubbleAssets => {
                let assets = files.bubble_assets();
                assets.borrow_mut().reload(self.arrangement.config);
                let tabs = self.arrangement.tabs.iter_mut();
                tabs.for_each(Tab::sync_asset_bubbles);
            }
            ReloadStep::Layouts => {
                let legacy = (self.home.path)(quantick_stores::indicator_state::STATE_FILE);
                self.arrangement.layout().reload_layouts(imported, &legacy);
            }
        }
    }
    fn visit_recent(&mut self, path: &Path) {
        let session = self.arrangement.workspace.files.session_mut();
        session.visit(path.to_string_lossy().into_owned());
        self.arrangement.refresh_recent_workspaces();
    }
    fn note(&mut self, message: String) {
        self.arrangement.chrome.note(message, instant_now());
    }
}

#[cfg(test)]
#[path = "workspace_bundle_tests.rs"]
mod tests;
