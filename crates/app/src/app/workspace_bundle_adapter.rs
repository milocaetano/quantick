//! Workspace bundle file actions: the window's side of
//! [`bundle_desk`]. The headless sequence owns the order of every save,
//! flush, reload and note; this adapter executes each step over the app's
//! stores and ports.
use crate::ui_state;
use crate::ui_state::WorkspaceExt;
use quantick_stores::bundle_desk::{self, CockpitDesk, ReloadStep};
use quantick_stores::symbols_file;

pub(super) fn report_picker_lost(toast: &mut crate::surfaces::ToastSurface) {
    tracing::warn!(target: "quantick::app", schema_version = 1_u8,
        event_code = "WORKSPACE_PICKER_LOST", action = "picker_reset",
        "the file dialog closed without an answer");
    let note = crate::workspace_bundle::PICKER_LOST_NOTE;
    crate::surfaces::toast::note(toast, note, std::time::Instant::now());
}

pub(crate) struct WorkspaceBundleAdapter<'a> {
    pub(super) alerts: &'a mut quantick_stores::alerts::AlertRuntime,
    /// The tab strip and chrome ports an import restores, borrowed once.
    pub(super) arrangement: super::arrangement_adapter::ArrangementAdapter<'a>,
    pub(super) indicator_settings:
        &'a mut crate::surfaces::indicator_settings::IndicatorSettingsSurface,
    pub(super) replay_view: &'a crate::surfaces::replay_browser::ReplayBrowser,
    pub(super) dialogs: &'a mut crate::surfaces::layout_dialogs::LayoutDialogsSurface,
    pub(super) added_symbols: &'a mut quantick_stores::symbols_file::AddedSymbols,
    pub(super) drawing_presets: &'a mut quantick_drawings::presets::PresetStore,
    pub(super) footprint_config: &'a mut crate::footprint_config::FootprintConfig,
    pub(super) chart_settings: &'a mut crate::surfaces::ChartSettingsSurface,
}

impl WorkspaceBundleAdapter<'_> {
    fn layout_adapter(&mut self) -> super::layout_wiring::LayoutAdapter<'_> {
        layout_adapter!(
            self.arrangement,
            self.arrangement.drawing_chrome,
            self.arrangement.toast,
            self.dialogs,
            self.indicator_settings
        )
    }
    fn maintain_chart_layers(&mut self) {
        let (tabs, active) = (&self.arrangement.tabs, self.arrangement.tabs.active_index());
        let read = tabs[active].flow_pane.layer_read();
        read.maintain(
            &mut self.arrangement.workspace.files,
            tabs.id_at(active),
            self.arrangement.style,
        );
    }
    fn restore_chart_layers(&mut self) {
        let active = self.arrangement.tabs.active_index();
        crate::chart_layers::restore(
            self.arrangement.workspace,
            self.arrangement.tabs,
            active,
            self.arrangement.style,
        );
    }
    /// Route the file dialog's answer: a chosen path runs the intent the
    /// dialog was opened for, a lost dialog is reported once.
    pub(crate) fn poll_picker(&mut self) {
        use quantick_platform::dialog::DialogAnswer;
        match self.arrangement.workspace.picker_mut().poll() {
            None | Some((_, DialogAnswer::Cancelled)) => {}
            Some((_, DialogAnswer::Lost)) => report_picker_lost(self.arrangement.toast),
            Some((intent, DialogAnswer::Chosen(path))) => self.dispatch(intent, &path),
        }
    }
    pub(super) fn dispatch(
        &mut self,
        intent: crate::workspace_picker::WorkspacePick,
        path: &std::path::Path,
    ) {
        match intent {
            crate::workspace_picker::WorkspacePick::Export => self.export_workspace_to(path),
            crate::workspace_picker::WorkspacePick::Import => self.import_workspace_from(path),
        }
    }
    /// Export the whole cockpit to one file; [`bundle_desk::export`] owns
    /// the order.
    pub(super) fn export_workspace_to(&mut self, path: &std::path::Path) {
        let stores = crate::store_home::COCKPIT_STORES;
        bundle_desk::export(self, path, stores, &crate::workspace_bundle::live_paths);
    }

    /// Open a workspace file over the live cockpit; [`bundle_desk::import`]
    /// owns the order.
    pub(super) fn import_workspace_from(&mut self, path: &std::path::Path) {
        let stores = crate::store_home::COCKPIT_STORES;
        bundle_desk::import(self, path, stores, &crate::workspace_bundle::live_paths);
    }

    /// Show the trader where the cockpit is kept, and open it.
    ///
    /// The answer to "where does this thing save my setup?" — which, before
    /// the durable home, had no single answer at all.
    pub(super) fn reveal_cockpit_home(&mut self) {
        let home = crate::store_home::home();
        let note = crate::workspace_bundle::cockpit_home_note(home.as_deref());
        self.note(note);
        let Some(home) = home else { return };
        // The journal panel's opener, not a second copy of the platform
        // table: two of them means the next fix lands on one and misses the
        // other. Best effort — the path is on the status line either way, so
        // a system with no file manager still answers the question.
        crate::paper_trading::reveal_folder(&home);
    }
}

/// Each step executed with the loader or writer the window already had, so an
/// imported cockpit is restored by exactly the code that restores one at
/// startup — a second, import-only restore path is how the two would drift.
impl CockpitDesk for WorkspaceBundleAdapter<'_> {
    fn save_workspace(&mut self, reason: &'static str) {
        let save = quantick_workspace::workspace_commit::DeskWrite::Save(reason);
        let _ = self
            .arrangement
            .reborrow()
            .commit_desk(self.replay_view, save);
    }
    fn flush_layouts(&mut self) {
        self.layout_adapter().flush_layouts();
    }
    fn flush_stores(&mut self) -> String {
        let _ = self.alerts.flush();
        self.maintain_chart_layers();
        let tabs = self.arrangement.tabs.iter_mut();
        tabs.for_each(crate::tab::Tab::sync_asset_bubbles);
        let assets = self.arrangement.workspace.files.bubble_assets();
        let unsaved = assets.borrow_mut().write_now();
        let tabs = self.arrangement.tabs.iter();
        let views = tabs.filter_map(|tab| tab.tape().asset());
        quantick_stores::bubble_asset_store::export_caveat(unsaved, views)
    }
    fn reload(&mut self, step: ReloadStep, imported: &[&str]) {
        let files = &mut self.arrangement.workspace.files;
        match step {
            ReloadStep::Alerts => {
                let _ = self.alerts.reload(crate::metrics::wall_clock_ms());
            }
            ReloadStep::Symbols => *self.added_symbols = symbols_file::load(files.symbols_path()),
            ReloadStep::DrawingPresets => {
                let file = crate::store_home::path(quantick_drawings::presets::PRESETS_FILE);
                *self.drawing_presets = quantick_drawings::presets::PresetStore::load_from(file);
            }
            ReloadStep::Footprint => {
                let file = files.footprint_settings_path();
                *self.footprint_config = crate::footprint_config::load(file);
            }
            ReloadStep::ChartSettings => super::chart_settings_wiring::reload(self.chart_settings),
            ReloadStep::IndicatorPresets => {
                let file = files.indicator_presets_path();
                self.arrangement.indicators.indicator_presets =
                    quantick_stores::indicator_presets::PresetStore::load(file);
            }
            ReloadStep::Book => files.book_mut().reload(),
            ReloadStep::Tabs => {
                let workspace = ui_state::load(files.ui_state_path())
                    .restore(&(*self.arrangement.config).clone());
                self.arrangement.restore_workspace(workspace);
            }
            ReloadStep::ChartLayers => self.restore_chart_layers(),
            // Every open tab wears the imported settings of its asset, so its
            // next edit files over them rather than over what it showed before.
            ReloadStep::BubbleAssets => {
                let assets = files.bubble_assets();
                assets.borrow_mut().reload(self.arrangement.config);
                let tabs = self.arrangement.tabs.iter_mut();
                tabs.for_each(crate::tab::Tab::sync_asset_bubbles);
            }
            ReloadStep::Layouts => self.layout_adapter().reload_layouts(imported),
        }
    }
    fn visit_recent(&mut self, path: &std::path::Path) {
        let session = self.arrangement.workspace.files.session_mut();
        session.visit(path.to_string_lossy().into_owned());
        self.arrangement.refresh_recent_workspaces();
    }
    fn note(&mut self, message: String) {
        crate::surfaces::toast::note(self.arrangement.toast, message, std::time::Instant::now());
    }
}

impl super::arrangement_adapter::ArrangementAdapter<'_> {
    /// The same ports for a shorter borrow, so an owner that holds the
    /// adapter can hand one out without listing its fields again.
    pub(super) fn reborrow(&mut self) -> super::arrangement_adapter::ArrangementAdapter<'_> {
        super::arrangement_adapter::ArrangementAdapter {
            tabs: self.tabs,
            config: self.config,
            style: self.style,
            pane_ids: self.pane_ids,
            workspace: self.workspace,
            indicators: self.indicators,
            #[cfg(any(feature = "scenario-harness", test))]
            harness: self.harness,
            toolrail: self.toolrail,
            tz: self.tz,
            dock: self.dock,
            show_perf: self.show_perf,
            record_deals: self.record_deals,
            history: self.history,
            drawing_chrome: self.drawing_chrome,
            toast: self.toast,
            surface: self.surface,
        }
    }
}
