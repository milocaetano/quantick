//! Resolved cockpit paths and desktop storage ports.
//!
//! [`WorkspaceFiles`] holds the store handles below the app; this shell adds
//! the pending OS dialogs and the clock the drawings binding reads. It neither
//! serializes documents nor resolves environment overrides.

use std::path::{Path, PathBuf};

use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::store_writer::StoreWriter;
use quantick_stores::workspace_files::WorkspaceFiles;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::layout_store::LayoutStore;

/// The workspace book beside `layouts`, its frame saves written on a thread of
/// their own: what the shipped shell opens.
#[must_use]
pub fn open_live_book(layouts: &Path) -> WorkspaceBookStore {
    let writer = StoreWriter::start::<quantick_feed::worker_threads::OsThreads>();
    WorkspaceBookStore::open_beside(layouts).with_writer(writer)
}

/// The app's one handle on where the workspace lives and whether it is saved.
///
/// Two fields sit beside the stores rather than inside them, because they
/// belong to no store in particular: the in-flight OS file dialogs are answers
/// on their way back from outside the process.
pub struct WorkspaceStore {
    /// The store handles, named at each call so the owner of a member shows.
    pub files: WorkspaceFiles,
    /// The native file dialog, while one is open, and what it is for. One at a
    /// time, and off the UI thread — the OS dialog never blocks a frame.
    picker: crate::workspace_picker::WorkspacePicker,
    /// The in-flight trades-folder dialog, if any. One at a time.
    trades_dir_picker: quantick_platform::dialog::DialogSlot,
    /// `paper-state.toml`: where the trades folder and shared ticket settings land.
    paper_state: PathBuf,
}

impl WorkspaceStore {
    /// Build the handle from paths each store has already resolved for itself.
    ///
    /// Every argument arrives resolved. Nothing in this module reads an
    /// environment variable or resolves a home, so a store pointed at a
    /// scratch file by `QUANTICK_*` still writes there. `open_book` opens the
    /// workspace book beside the layouts file: the shipped shell passes
    /// [`open_live_book`], and a test build injects a book of
    /// its own per app.
    pub fn new(
        paths: ResolvedStorePaths,
        mut layouts: LayoutStore,
        trades_dir: PathBuf,
        paper_state: PathBuf,
        open_book: impl FnOnce(&Path) -> WorkspaceBookStore,
    ) -> Self {
        let book = open_book(layouts.path());
        book.bind_drawings(&mut layouts, std::time::Instant::now());
        Self {
            files: WorkspaceFiles::new(paths, layouts, book, trades_dir),
            picker: Default::default(),
            trades_dir_picker: Default::default(),
            paper_state,
        }
    }

    /// Where the trades folder and the shared ticket settings are recorded.
    #[must_use]
    pub fn paper_state(&self) -> &Path {
        &self.paper_state
    }

    /// Whether a workspace file dialog is already open. One at a time.
    #[must_use]
    pub fn picker_open(&self) -> bool {
        self.picker.is_open()
    }

    /// The workspace dialog's slot. One at a time.
    pub fn picker_mut(&mut self) -> &mut crate::workspace_picker::WorkspacePicker {
        &mut self.picker
    }

    /// The trades-folder dialog's slot. One at a time.
    pub fn trades_dir_picker(&mut self) -> &mut quantick_platform::dialog::DialogSlot {
        &mut self.trades_dir_picker
    }

    /// Point the layouts and the book beside them at a scratch file; see
    /// [`WorkspaceFiles::set_ui_state_path`].
    #[cfg(feature = "test-support")]
    pub fn set_layouts_path(&mut self, path: PathBuf) {
        self.files.book_mut().move_beside(&path);
        self.files.layouts_mut().set_path(path);
    }
}
