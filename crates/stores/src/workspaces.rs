//! The workspaces file: validation and guarded disk persistence, beside the
//! layouts file. The book itself is [`quantick_workspace::workspace_book`].
use crate::StoreError;
use crate::pane_setting;
use crate::store_writer::StoreWriter;
use quantick_workspace::book_upkeep::UpkeepSave;
use quantick_workspace::write_refusal::guard_write;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::versioned_store::{self, Opened};

pub use quantick_workspace::workspace_book::{
    BookParseError, CreateOutcome, DEFAULT_WORKSPACE, DeleteOutcome, MAX_WORKSPACE_NAME,
    RenameOutcome, SaveOutcome, SeedTab, SetOutcome, TabWorkspaceState, UNDO_WINDOW_MS,
    UndoOutcome, UnsavedEdits, Unsynced, WORKSPACES_FILE, WorkspaceBook, WorkspaceListing,
    WorkspaceRefusal, capture_recipe, parse_book,
};
pub use quantick_workspace::workspace_colour::{
    ColourOutcome, ColourTaken, Rgb, WorkspaceColour, hex, hsv_rgb, parse_typed_hex, rgb_hsv,
};

mod look;
pub mod palette;
pub use look::WorkspaceLook;
pub use quantick_workspace::workspace_recipe::{PaneRecipe, WorkspaceRecipe};
pub use quantick_workspace::workspace_sync::{TabAdoption, TabRecipeSync};

/// The file beside a layouts file.
#[must_use]
pub fn path_beside(layouts: &Path) -> PathBuf {
    layouts.with_file_name(WORKSPACES_FILE)
}

/// The bundle section gate.
///
/// # Errors
/// The parser's reason when the document is invalid.
pub fn validate(text: &str) -> Result<(), StoreError> {
    parse_book(text).map(|_| ()).map_err(StoreError::parse)
}

/// Read the file; the flag says it must not be written back. A refused file is
/// set aside as `.unreadable-N` ([`crate::versioned_store`]); if that fails,
/// never save over it.
#[must_use]
pub fn load(path: &Path) -> (WorkspaceBook, bool) {
    let parse = |text: &str| {
        let settled = parse_book(text).map(|mut book| {
            book.drop_default_settings(|id, index, value| {
                pane_setting::holds_default(id, index, value, pane_setting::PANE_SETTINGS)
            });
            // A tab reads a retired built-in back under its twin's name:
            // left as saved, every such workspace would open edited.
            book.rename_scripts(crate::script_library::twin_name);
            book
        });
        settled.map_err(|error| match error {
            BookParseError::Version(found) => versioned_store::Unusable::of_version(
                found,
                quantick_workspace::workspace_book::FORMAT_VERSION,
            ),
            error => versioned_store::Unusable::Unreadable(error.to_string()),
        })
    };
    match versioned_store::open(path, "Workspaces", parse) {
        Opened::Loaded(book) => (book, false),
        Opened::Missing | Opened::SetAside(_) => (WorkspaceBook::default(), false),
        Opened::Refused => (WorkspaceBook::default(), true),
    }
}

/// Write the book through a temp sibling and a rename.
///
/// # Errors
/// This session writes no store, or the write failed; nothing reached disk.
pub fn save(path: &Path, book: &WorkspaceBook) -> Result<(), StoreError> {
    guard_write(path)?;
    let written = toml::to_string_pretty(book)
        .map_err(StoreError::parse)
        .and_then(|text| crate::atomic_write::atomic_write(path, text).map_err(StoreError::Io));
    if let Err(error) = &written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "WORKSPACES_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "workspaces_not_saved",
            "could not save the workspaces"
        );
    }
    written
}

/// The book at its resolved path, and whether this session may write it.
#[derive(Debug)]
pub struct WorkspaceBookStore {
    book: WorkspaceBook,
    path: PathBuf,
    blocked: bool,
    sync: TabRecipeSync,
    drawing_reservation: Cell<(u64, Option<Instant>)>,
    /// Writes the frame's drawing and layout saves; without one they run in it.
    writer: Option<StoreWriter>,
}

impl WorkspaceBookStore {
    #[must_use]
    pub fn open_beside(layouts: &Path) -> Self {
        Self::open_at(path_beside(layouts))
    }

    #[must_use]
    pub fn open_at(path: PathBuf) -> Self {
        let (book, blocked) = load(&path);
        Self {
            book,
            path,
            blocked,
            sync: TabRecipeSync::default(),
            drawing_reservation: Cell::new((0, None)),
            writer: None,
        }
    }

    /// Hand the frame's drawing and layout saves to `writer`.
    #[must_use]
    pub fn with_writer(mut self, writer: Option<StoreWriter>) -> Self {
        self.writer = writer;
        self
    }

    #[must_use]
    pub fn book(&self) -> &WorkspaceBook {
        &self.book
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn book_mut(&mut self) -> &mut WorkspaceBook {
        &mut self.book
    }

    /// Upgrade stable identities before moving legacy drawings into those scopes.
    pub fn bind_drawings(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        now: Instant,
    ) {
        if self.ensure_drawing_identities(now).is_ok() {
            crate::market_settings::migrate_workspace_scopes(layouts, &self.book, now);
        }
    }

    fn ensure_drawing_identities(&self, now: Instant) -> Result<bool, StoreError> {
        if self.drawing_reservation.get().0 >= self.book.workspace_id_highwater() {
            return Ok(false);
        }
        self.persist().inspect_err(|_| {
            self.drawing_reservation.set((0, Some(now)));
        })?;
        Ok(true)
    }

    /// Reserve workspace identities and layout IDs before publishing a scoped drawing identity.
    ///
    /// # Errors
    /// A workspace or layout identity could not be made durable.
    pub fn reserve_drawing_identities(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        now: Instant,
    ) -> Result<(), StoreError> {
        self.sync_layout_policy(layouts, now);
        if self.ensure_drawing_identities(now)? {
            crate::market_settings::migrate_workspace_scopes(layouts, &self.book, now);
        }
        crate::market_settings::reserve_layout_identities(layouts, now)
    }

    /// Read or change a scoped drawing preference after reserving its owners.
    ///
    /// # Errors
    /// A required identity or drawing preference write failed.
    pub fn drawing_autosave(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        key: &crate::market_settings::DrawingKey,
        on: Option<bool>,
        now: Instant,
    ) -> Result<(bool, bool), StoreError> {
        if on.is_some() {
            self.reserve_drawing_identities(layouts, now)?;
        }
        crate::market_settings::drawing_autosave(layouts, key, on, now)
    }

    /// Publish an alert target only after its complete owner chain is durable.
    ///
    /// # Errors
    /// An owner reservation, drawing write or exact identity verification failed.
    pub fn commit_drawing_identity(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        key: &crate::market_settings::DrawingKey,
        identity: &quantick_workspace::drawing_identity::DurableDrawingRef,
        now: Instant,
    ) -> Result<(), crate::market_settings::TargetResolveError> {
        self.reserve_drawing_identities(layouts, now)
            .map_err(|error| {
                crate::market_settings::TargetResolveError::WriteFailed(error.to_string())
            })?;
        crate::market_settings::commit_identity(layouts, key, identity, now)
    }

    /// Write drawings under the independent configuration and identity gates.
    pub fn persist_drawings(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        now: Instant,
        immediate: bool,
    ) {
        // Before any way out: an exit waits even when it then writes nothing.
        if immediate {
            layouts.finish_writes();
        } else {
            layouts.poll_writes(now);
        }
        self.sync_layout_policy(layouts, now);
        let retry_waits = self.drawing_reservation.get().1.is_some_and(|failed| {
            now.saturating_duration_since(failed)
                < quantick_workspace::layout_commit::LAYOUTS_SAVE_DEBOUNCE
        });
        if !immediate && retry_waits {
            return;
        }
        match self.ensure_drawing_identities(now) {
            Ok(true) => crate::market_settings::migrate_workspace_scopes(layouts, &self.book, now),
            Ok(false) => {}
            Err(_) => return,
        }
        if immediate {
            crate::market_settings::flush(layouts, now);
        } else {
            crate::market_settings::save_settled(layouts, self.writer.as_ref(), now);
        }
    }

    fn sync_layout_policy(
        &self,
        layouts: &mut quantick_workspace::layout_store::LayoutStore,
        now: Instant,
    ) {
        if layouts.set_configuration_autosave(self.autosave()) && layouts.configuration_changed() {
            layouts.mark_changed(now);
        }
    }

    #[must_use]
    pub fn autosave(&self) -> bool {
        self.book.autosave()
    }
    pub fn set_autosave(&mut self, on: bool) {
        self.book.set_autosave(on);
    }

    /// A tab's workspace name and dirty flag; an unknown tab is on `Default`, clean.
    #[must_use]
    pub fn tab_row(&self, tab: u64) -> (String, bool) {
        self.book.tab_state(tab).map_or_else(
            || (DEFAULT_WORKSPACE.to_owned(), false),
            |state| (state.workspace.to_owned(), state.modified),
        )
    }

    pub fn saved_recipe(&self, tab: u64) -> Option<&WorkspaceRecipe> {
        self.book.recipe(&self.tab_row(tab).0)
    }

    /// Live comparison used before the periodic workspace upkeep has run.
    pub fn unsaved(&self, tab: u64, live: Option<WorkspaceRecipe>) -> bool {
        let live = live.map(|live| self.sync.unjoined(tab, live));
        let differs = self
            .saved_recipe(tab)
            .zip(live)
            .is_some_and(|(saved, live)| !saved.holds(&live));
        differs && !self.autosave()
    }

    pub fn canvas_layout(
        &self,
        tab: u64,
        state: &quantick_workspace::canvas::CanvasState,
    ) -> (String, bool, quantick_workspace::canvas::LayoutMarks) {
        let (workspace, unsaved) = self.tab_row(tab);
        let saved = self
            .book
            .recipe(&workspace)
            .map(quantick_workspace::canvas_layout::recipe_canvas);
        (
            workspace,
            unsaved,
            quantick_workspace::canvas::LayoutMarks::of(state, saved.as_ref(), unsaved),
        )
    }

    #[must_use]
    pub fn sync(&self) -> &TabRecipeSync {
        &self.sync
    }

    pub fn sync_mut(&mut self) -> &mut TabRecipeSync {
        &mut self.sync
    }

    #[must_use]
    pub fn parts(&self) -> (&WorkspaceBook, &TabRecipeSync) {
        (&self.book, &self.sync)
    }

    pub fn parts_mut(&mut self) -> (&mut WorkspaceBook, &mut TabRecipeSync) {
        (&mut self.book, &mut self.sync)
    }

    pub fn tab_holdings(&self) -> impl Iterator<Item = (u64, &str, bool)> + Clone {
        quantick_workspace::book_upkeep::tab_holdings(self.parts())
    }

    pub fn take_shown_sets(&mut self, tab: u64) {
        quantick_workspace::book_upkeep::take_shown_sets(&mut self.book, &self.sync, tab);
    }

    pub fn forget_tab(&mut self, tab: u64) {
        self.book.close_tab(tab);
        self.sync.forget(tab);
    }

    /// Read the file again after an import wrote it.
    pub fn reload(&mut self) {
        let autosave = self.book.autosave();
        (self.book, self.blocked) = load(&self.path);
        self.book.set_autosave(autosave);
        self.sync.restart();
        self.drawing_reservation.set((0, None));
    }

    pub fn move_beside(&mut self, layouts: &Path) {
        self.path = path_beside(layouts);
        self.drawing_reservation.set((0, None));
    }

    /// Write the recipes.
    ///
    /// # Errors
    /// As [`save`], or the file holds what this session could not read and
    /// must not be written over.
    pub fn persist(&self) -> Result<(), StoreError> {
        if self.blocked {
            return Err(StoreError::invalid(format!(
                "{} could not be read at launch and is left untouched",
                self.path.display()
            )));
        }
        save(&self.path, &self.book)?;
        self.drawing_reservation
            .set((self.book.workspace_id_highwater(), None));
        Ok(())
    }

    /// Write what the frame's upkeep asked for; a refused write is logged.
    pub fn save_upkeep(&self, save: UpkeepSave) {
        match save {
            UpkeepSave::Nothing => {}
            UpkeepSave::SeededBook => self.save_seeds(),
        }
    }

    fn save_seeds(&self) {
        if let Err(reason) = self.persist() {
            tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                event_code = "WORKSPACES_SEED_NOT_SAVED", reason = %reason,
                action = "seeded_for_this_session_only",
                "the workspaces seeded from the open tabs were not saved");
        }
    }
}

#[cfg(test)]
#[path = "workspaces_tests.rs"]
mod workspaces_tests;

#[cfg(test)]
mod colour_ink_tests;
