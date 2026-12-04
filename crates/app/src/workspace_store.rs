//! Resolved cockpit paths and desktop storage ports.
//!
//! [`WorkspaceFiles`] holds the store handles below the app; this shell adds
//! the pending OS dialogs and the clock the drawings binding reads. It neither
//! serializes documents nor resolves environment overrides.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

pub(crate) use quantick_workspace::layout_store::LayoutStore;

pub(crate) use quantick_stores::paths::ResolvedStorePaths;
use quantick_stores::workspace_files::WorkspaceFiles;

/// The app's one handle on where the workspace lives and whether it is saved.
///
/// Two fields sit beside the stores rather than inside them, because they
/// belong to no store in particular: the in-flight OS file dialogs are answers
/// on their way back from outside the process.
pub(crate) struct WorkspaceStore {
    files: WorkspaceFiles,
    /// The native file dialog, while one is open, and what it is for. One at a
    /// time, and off the UI thread — the OS dialog never blocks a frame.
    picker: crate::workspace_picker::WorkspacePicker,
    /// The in-flight trades-folder dialog, if any. One at a time.
    trades_dir_picker: quantick_platform::dialog::DialogSlot,
}

impl Deref for WorkspaceStore {
    type Target = WorkspaceFiles;
    fn deref(&self) -> &WorkspaceFiles {
        &self.files
    }
}

impl DerefMut for WorkspaceStore {
    fn deref_mut(&mut self) -> &mut WorkspaceFiles {
        &mut self.files
    }
}

#[cfg(test)]
pub(crate) use crate::workspace_picker::WorkspacePick;

/// The book beside the layouts file. Under test every app holds a file of its
/// own: the tests of one process share a scratch home, and one test's seeded
/// workspaces must not decide how another test's tabs open.
#[cfg(not(test))]
fn open_book(layouts: &Path) -> quantick_stores::workspaces::WorkspaceBookStore {
    quantick_stores::workspaces::WorkspaceBookStore::open_beside(layouts)
}

#[cfg(test)]
fn open_book(layouts: &Path) -> quantick_stores::workspaces::WorkspaceBookStore {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = layouts.with_file_name(format!("workspaces-{index}.toml"));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).expect("a scratch folder");
    }
    quantick_stores::workspaces::WorkspaceBookStore::open_at(path)
}

impl WorkspaceStore {
    /// Build the handle from paths each store has already resolved for itself.
    ///
    /// Every argument arrives resolved. Nothing in this module reads an
    /// environment variable or calls [`crate::store_home::resolve`], so a
    /// store pointed at a scratch file by `QUANTICK_*` still writes there.
    pub(crate) fn new(
        paths: ResolvedStorePaths,
        mut layouts: LayoutStore,
        trades_dir: PathBuf,
    ) -> Self {
        let book = open_book(layouts.path());
        book.bind_drawings(&mut layouts, std::time::Instant::now());
        Self {
            files: WorkspaceFiles::new(paths, layouts, book, trades_dir),
            picker: Default::default(),
            trades_dir_picker: Default::default(),
        }
    }

    #[cfg(test)]
    /// Whether a workspace file dialog is already open. One at a time.
    pub(crate) fn picker_open(&self) -> bool {
        self.picker.is_open()
    }
    pub(crate) fn picker_mut(&mut self) -> &mut crate::workspace_picker::WorkspacePicker {
        &mut self.picker
    }

    /// The trades-folder dialog's slot. One at a time.
    pub(crate) fn trades_dir_picker(&mut self) -> &mut quantick_platform::dialog::DialogSlot {
        &mut self.trades_dir_picker
    }

    /// Point the layouts and the book beside them at a scratch file; see
    /// [`WorkspaceFiles::set_ui_state_path`].
    #[cfg(test)]
    pub(crate) fn set_layouts_path(&mut self, path: PathBuf) {
        self.book.move_beside(&path);
        self.layouts.set_path(path);
    }
}
