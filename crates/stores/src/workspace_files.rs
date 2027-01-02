//! The window's handles on where the workspace lives and whether it is saved.
//!
//! Contract: [`WorkspaceFiles`] holds every store the window opens once per run
//! beside the resolved paths it was handed; it opens no dialog, reads no
//! environment and never resolves a path. `LayoutSession`, `LayoutCommitPolicy`
//! and [`WorkspaceCommitSession`] own the documents, membership and persistence
//! decisions; this module only keeps their handles together. The window owns
//! the value and the OS dialogs beside it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use quantick_layers::{LayerActions, SavedLayers};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::workspace_commit::WorkspaceCommitSession;

use crate::bubble_asset_store::{AssetBubblesStore, SharedAssetBubbles};
use crate::market_settings::MarketSettingsStore;
use crate::paths::ResolvedStorePaths;
use crate::workspaces::{WorkspaceBook, WorkspaceBookStore};
use quantick_workspace::arrangement_document::SavedTab;
use quantick_workspace::workspace_document::Workspace;

/// Four named parts stay separate inside because they answer different
/// questions and have different lifetimes — a path is fixed for the run, the
/// layout rule changes every edit, the layer baseline changes per tab, the
/// session state changes per menu action — and folding them into one flat bag
/// would lose exactly the structure that makes the layout rule guardable.
///
/// The trades folder sits beside them because it is a machine fact the window
/// hands to every tab it opens.
pub struct WorkspaceFiles {
    paths: ResolvedStorePaths,
    layouts: LayoutStore,
    /// The workspace book, beside the layouts file.
    book: WorkspaceBookStore,
    layers: SavedLayers,
    session: WorkspaceCommitSession,
    /// The recent-on-disk menu projection. Filesystem existence is a shell
    /// observation, refreshed only on adoption or a recent-file visit.
    recent_on_disk: Vec<PathBuf>,
    /// Where trades save this run — resolved once at boot (environment > the
    /// user's stored pick > config) and updated by the panel's folder picker;
    /// new tabs journal here too.
    trades_dir: PathBuf,
    /// Every asset's bubble settings, which every tab binds to.
    bubble_assets: SharedAssetBubbles,
}

impl WorkspaceFiles {
    /// Hold stores the window has already opened at paths it has already
    /// resolved, and load the bubble assets from theirs.
    pub fn new(
        paths: ResolvedStorePaths,
        layouts: LayoutStore,
        book: WorkspaceBookStore,
        trades_dir: PathBuf,
    ) -> Self {
        Self {
            bubble_assets: AssetBubblesStore::load(paths.bubble_assets.clone()).shared(),
            paths,
            layouts,
            book,
            layers: SavedLayers::default(),
            session: WorkspaceCommitSession::default(),
            recent_on_disk: Vec::new(),
            trades_dir,
        }
    }

    /// Every asset's bubble settings, which every tab binds to.
    pub fn bubble_assets(&self) -> &SharedAssetBubbles {
        &self.bubble_assets
    }

    /// Where the picker's added instruments persist.
    pub fn symbols_path(&self) -> &Path {
        &self.paths.symbols
    }

    /// Where layer visibility persists.
    pub fn chart_layers_path(&self) -> &Path {
        &self.paths.chart_layers
    }

    /// Where the footprint's live edits persist.
    pub fn footprint_settings_path(&self) -> &Path {
        &self.paths.footprint_settings
    }

    /// Where the settings dialog's named input setups persist.
    pub fn indicator_presets_path(&self) -> &Path {
        &self.paths.indicator_presets
    }

    /// Where the workspace persists.
    pub fn ui_state_path(&self) -> &Path {
        &self.paths.ui_state
    }

    /// The layout book and the rule that guards it.
    pub fn layouts(&self) -> &LayoutStore {
        &self.layouts
    }

    /// The same, for the edits and the debounced save.
    pub fn layouts_mut(&mut self) -> &mut LayoutStore {
        &mut self.layouts
    }

    /// The workspace book, beside the layouts file.
    pub fn book(&self) -> &WorkspaceBookStore {
        &self.book
    }

    /// The same, for tab membership and drawing edits.
    pub fn book_mut(&mut self) -> &mut WorkspaceBookStore {
        &mut self.book
    }

    /// The layouts beside the book they are read with, borrowed apart.
    pub fn layouts_with_book(&mut self) -> (&mut LayoutStore, &WorkspaceBookStore) {
        (&mut self.layouts, &self.book)
    }

    /// The same, for the per-frame compare that writes a switch down.
    pub fn layers_mut(&mut self) -> &mut SavedLayers {
        &mut self.layers
    }

    pub fn canvas_settings(&mut self) -> (&mut MarketSettingsStore, &mut LayerActions) {
        (self.layouts.market_mut(), &mut self.layers.actions)
    }

    /// What the Workspace menu knows without asking the filesystem.
    pub fn session(&self) -> &WorkspaceCommitSession {
        &self.session
    }

    /// The same, for the menu actions that change it.
    pub fn session_mut(&mut self) -> &mut WorkspaceCommitSession {
        &mut self.session
    }

    pub fn recent_on_disk(&self) -> &[PathBuf] {
        &self.recent_on_disk
    }

    pub fn set_recent_on_disk(&mut self, existing: Vec<PathBuf>) {
        self.recent_on_disk = existing;
    }

    pub fn commit_parts(
        &mut self,
    ) -> (
        &mut WorkspaceCommitSession,
        &Path,
        &WorkspaceBook,
        &mut LayoutStore,
    ) {
        (
            &mut self.session,
            &self.paths.ui_state,
            self.book.book(),
            &mut self.layouts,
        )
    }

    /// Adopt a restored workspace's installation settings: autosave, the
    /// session fields and whether the file exists. One stat at restore, so
    /// the Reset entry gates on a field instead of the filesystem; a file
    /// with no tabs still counts, since it carries the autosave setting.
    /// Returns the notice naming the tabs that wait for a market.
    pub fn adopt_saved_settings(&mut self, workspace: &Workspace) -> Option<String> {
        self.book.set_autosave(workspace.auto_save);
        self.session.adopt(
            workspace.save_on_exit,
            workspace.saved.clone(),
            workspace.parked.clone(),
            workspace.recent_workspaces.clone(),
        );
        self.session.set_saved(self.paths.ui_state.exists());
        let replaced = (workspace.replaced_bars || self.book.book().replaced_bars).then(|| {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "SAVED_BARS_REPLACED", action = "open_default_tick_bar",
                "a saved file names a bar kind that does not exist");
            "A saved chart used a bar type that no longer exists; it opens on tick".to_owned()
        });
        let notes: Vec<String> = (crate::ui_state::parked_notice(workspace).into_iter())
            .chain(replaced)
            .collect();
        (!notes.is_empty()).then(|| notes.join(". "))
    }

    /// Tab `tab` was restored from `saved`: the book resolves its workspace
    /// and the sync records its arrival.
    pub fn arrive_saved(&mut self, tab: u64, saved: &SavedTab) {
        let workspace = self.book.book_mut().restore_saved_workspace(tab, saved);
        let copy = saved.workspace_copy.clone();
        self.book.sync_mut().arrive(tab, workspace, copy);
    }

    /// After a restore, drop the private layouts no tab names: not a restored
    /// one, nor one a bookmark or the wait for its market still holds. A desk
    /// that names no layout at all could not be read, so nothing is dropped.
    pub fn prune_after_restore(&mut self, restored: &[SavedTab], now: Instant) {
        let session = &self.session;
        let bookmarked =
            (session.bookmarks().iter()).flat_map(|entry| entry.tabs.iter().chain(&entry.parked));
        let awaited: BTreeSet<_> = (session.parked().iter().chain(bookmarked))
            .flat_map(SavedTab::layout_ids)
            .collect();
        let mut named = restored.iter().flat_map(SavedTab::layout_ids).peekable();
        if named.peek().is_some() || !awaited.is_empty() {
            self.layouts.prune_private(named, awaited, now);
        }
    }

    /// Where trades save this run.
    pub fn trades_dir(&self) -> &Path {
        &self.trades_dir
    }

    /// The panel's folder picker chose a new one.
    pub fn set_trades_dir(&mut self, dir: PathBuf) {
        self.trades_dir = dir;
    }
}

/// Point a store at a scratch file for the length of one test.
///
/// Test-only, and deliberately so: in a running app a store's path is resolved
/// once at construction and never moves, which is what makes "where does this
/// write?" answerable from the launch alone. A test needs the opposite — it
/// builds an app, then redirects one store at the temporary file it is about to
/// inspect — and that is the only reason a setter exists at all. `test-paths`
/// is on only in test builds, so it compiles out of the shipped binary.
#[cfg(any(test, feature = "test-paths"))]
impl WorkspaceFiles {
    /// What the chart-layer file already says.
    pub fn layers(&self) -> &SavedLayers {
        &self.layers
    }

    pub fn set_ui_state_path(&mut self, path: PathBuf) {
        self.paths.ui_state = path;
    }

    pub fn set_symbols_path(&mut self, path: PathBuf) {
        self.paths.symbols = path;
    }

    pub fn set_chart_layers_path(&mut self, path: PathBuf) {
        self.paths.chart_layers = path;
    }
}
