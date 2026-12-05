//! The live window a desk write reads: the arrangement as it stands and the
//! replay browser's standing pick, behind
//! `quantick_workspace::workspace_commit::LiveDesk`. Read only when a write
//! asks, so the idle frame reads nothing.
use quantick_workspace::arrangement_document::{SavedChrome, SavedTab};
use quantick_workspace::workspace_book::WorkspaceBook;
use quantick_workspace::workspace_commit::LiveDesk;

use crate::tab_record::{ArrangementRead, TabRecordRead};

/// The window's arrangement and the replay browser beside it.
pub struct LiveView<'a, T> {
    pub arrangement: ArrangementRead<'a, T>,
    pub replay: &'a crate::replay_browser::State,
}

impl<T: TabRecordRead> LiveDesk for LiveView<'_, T> {
    fn arrangement(&self, book: &WorkspaceBook) -> (usize, Vec<SavedTab>, SavedChrome) {
        let (tabs, chrome) = self.arrangement.capture_arrangement(book);
        (self.arrangement.tabs.captured_active_index(), tabs, chrome)
    }
    fn starred_tools(&self) -> Vec<String> {
        let favorites = self.arrangement.toolrail.favorites.iter();
        favorites.map(|tool| tool.id().to_owned()).collect()
    }
    /// The trader's pick, never the folder in use: a run under
    /// `QUANTICK_REPLAY_DIR` must not write a QA path into their workspace.
    fn replay_pick(&self) -> Option<&str> {
        self.replay.stored.as_deref()
    }
    fn replay_day_before(&self) -> Option<bool> {
        self.replay.day_before_stored
    }
    fn inspector_position(&self) -> Option<[f32; 2]> {
        self.arrangement.inspector.remembered_position()
    }
}
