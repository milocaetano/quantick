//! The window's desk writes, executed over the workspace files.
//!
//! Contract: [`WorkspaceFiles::commit`] runs one
//! [`DeskWrite`](quantick_workspace::workspace_commit::DeskWrite) against the
//! workspace file, reading the live window through
//! [`LiveDesk`](quantick_workspace::workspace_commit::LiveDesk) only when the
//! write needs it, and answers whether it reached the disk and what the status
//! bar should say. `WorkspaceCommitSession` decides what goes in the file;
//! this module reads, writes and logs it. The window shows the note.

use quantick_workspace::workspace_commit::{
    self as commit, DeskWrite, DocumentEdit, FrameSave, LiveDesk, WritePurpose,
};

use crate::ui_state;
use crate::workspace_files::WorkspaceFiles;

/// What a desk write did: whether it reached the disk, and the status-bar
/// note it owes the trader, if any.
#[derive(Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct DeskWritten {
    pub written: bool,
    pub note: Option<String>,
}

impl DeskWritten {
    fn quiet(written: bool) -> Self {
        Self {
            written,
            note: None,
        }
    }
}

impl WorkspaceFiles {
    /// Run `write` against the workspace file; see the module contract.
    pub fn commit(&mut self, write: DeskWrite, live: &dyn LiveDesk) -> DeskWritten {
        match write {
            DeskWrite::Save(reason) => self.save(reason, live),
            DeskWrite::Forget => self.forget(live),
            // A file holding only standing choices has no desk to forget: the
            // write says nothing changed rather than claiming one.
            DeskWrite::ForgetSavedDesk => {
                if ui_state::load(self.ui_state_path()).tabs.is_empty() {
                    DeskWritten::default()
                } else {
                    self.forget(live)
                }
            }
            DeskWrite::SetReopen(reopen) => self.write_reopen(reopen),
            DeskWrite::AutoSave(on) => {
                self.edit("UI_STATE_AUTOSAVE_WRITTEN", DocumentEdit::AutoSave(on))
            }
            DeskWrite::ReplayFolder(folder) => self.write_replay_folder(folder),
            DeskWrite::ReplayDayBefore(enabled) => self.write_replay_day_before(enabled),
            DeskWrite::Favorites => self.write_favorites(live),
            DeskWrite::Frame(facts) => match self.session_mut().frame(facts) {
                FrameSave::Wait => DeskWritten::default(),
                FrameSave::Full => self.save("exit", live),
                // Mid-session and unacknowledged: parking a popup is not a
                // statement about the tabs, and a toast after every small
                // gesture would turn the one acknowledgement channel into
                // wallpaper. The log still names the write.
                FrameSave::Inspector => {
                    let (session, path, _, _) = self.commit_parts();
                    let position = live.inspector_position();
                    DeskWritten::quiet(ui_state::write_inspector_position(path, session, position))
                }
            },
        }
    }

    /// Write the whole window and say so. A failed write says *that*: being
    /// told "saved" and finding out at the next launch is the one outcome
    /// worth engineering against.
    fn save(&mut self, reason: &'static str, live: &dyn LiveDesk) -> DeskWritten {
        let (session, path, book, layouts) = self.commit_parts();
        let workspace = session.document(live, book);
        let saved = ui_state::save_cockpit(path, &workspace, layouts, reason);
        session.note_write(WritePurpose::Full, saved);
        DeskWritten {
            written: saved,
            note: Some(commit::saved_note(workspace.tabs.len(), saved)),
        }
    }

    /// Change one standing choice in the file, leaving everything else in it
    /// exactly as it was. A file this build cannot read is never rewritten
    /// (see [`ui_state::load_for_edit`]) and the note says so.
    fn edit(&mut self, event_code: &'static str, edit: DocumentEdit) -> DeskWritten {
        let (session, path, _, _) = self.commit_parts();
        match ui_state::edit_session_file(path, session, edit, event_code) {
            Some(written) => DeskWritten::quiet(written),
            None => DeskWritten {
                written: false,
                note: Some(commit::UNREADABLE_NOTE.to_owned()),
            },
        }
    }

    /// Change the reopen choice and write only it; a failed write takes the
    /// choice back, so a retry writes again. A choice is not a desk, so the
    /// session still reads as nothing saved.
    fn write_reopen(&mut self, reopen: bool) -> DeskWritten {
        let before = self.session().save_on_exit();
        self.session_mut().set_save_on_exit(reopen);
        let answer = self.edit("UI_STATE_STANDING_WRITTEN", DocumentEdit::Bookmarks);
        let session = self.session_mut();
        session.note_write(WritePurpose::Favorites, answer.written);
        if !answer.written {
            session.set_save_on_exit(before);
        }
        answer
    }

    /// A standing choice, written on the spot rather than at exit: "it forgot
    /// my folder again" must not be one crash away.
    fn write_replay_folder(&mut self, folder: Option<String>) -> DeskWritten {
        let action = if folder.is_some() {
            "store_replay_folder"
        } else {
            "forget_replay_folder"
        };
        let shown = folder.clone().unwrap_or_default();
        let edit = DocumentEdit::ReplayFolder(folder);
        let answer = self.edit("REPLAY_FOLDER_REMEMBERED", edit);
        let session = self.session_mut();
        session.note_write(WritePurpose::ReplayPreference, answer.written);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "REPLAY_FOLDER_REMEMBERED",
            folder = shown,
            written = answer.written,
            action,
            "the replay folder is now the one this workspace opens on"
        );
        answer
    }

    /// Whether yesterday is on the chart: a standing choice, written on the spot.
    fn write_replay_day_before(&mut self, enabled: bool) -> DeskWritten {
        let edit = DocumentEdit::ReplayDayBefore(enabled);
        let answer = self.edit("REPLAY_DAY_BEFORE_REMEMBERED", edit);
        let session = self.session_mut();
        session.note_write(WritePurpose::ReplayPreference, answer.written);
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "REPLAY_DAY_BEFORE_REMEMBERED",
            enabled,
            written = answer.written,
            action = if enabled {
                "join_day_before"
            } else {
                "chosen_day_only"
            },
            "the day before is now what this workspace opens recordings with"
        );
        answer
    }

    /// The tools the trader just starred or unstarred.
    ///
    /// `save_on_exit` does not gate it: a starred tool is not an arrangement.
    /// `workspace_saved` is left alone: starring a tool creates no startup
    /// arrangement for Reset to forget.
    fn write_favorites(&mut self, live: &dyn LiveDesk) -> DeskWritten {
        // A rail a launch hook dressed is not one the trader curated: a
        // validation run must not write a QA list into their workspace.
        if self.session().favorites_are_staged() {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "TOOL_FAVORITES_NOT_WRITTEN",
                action = "staged_by_hook",
                "a run under QUANTICK_TOOL_FAVORITES does not write the rail down"
            );
            return DeskWritten::default();
        }
        let tools = live.starred_tools();
        let count = tools.len();
        let answer = self.edit("TOOL_FAVORITES_REMEMBERED", DocumentEdit::Favorites(tools));
        let written = answer.written;
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TOOL_FAVORITES_REMEMBERED",
            tools = count,
            written,
            action = if written { "favorites_written" } else { "favorites_not_written" },
            "the rail's pinned tools are now what this workspace opens on"
        );
        answer
    }

    /// Forget the startup arrangement: the next launch opens on the configured
    /// defaults. The window on screen is left alone.
    ///
    /// Every standing choice survives — the bookmarks above all, since coming
    /// back after a reset is the whole reason to name one; and the stars, the
    /// replay folder and the recent files, which were never part of the
    /// layout. While any is held the file is edited rather than rebuilt, so
    /// a field nobody named stays by construction; otherwise it is deleted.
    fn forget(&mut self, live: &dyn LiveDesk) -> DeskWritten {
        let stars = live.starred_tools();
        let (stars_kept, star_count) = (!stars.is_empty(), stars.len());
        let autosave = self.book().autosave();
        let session = self.session();
        let kept = session.reset_keeps(stars_kept, live.replay_pick().is_some(), autosave);
        let forgotten = if kept {
            let edit = DocumentEdit::ClearStartup { favorites: stars };
            self.edit("UI_STATE_FORGOTTEN", edit).written
        } else {
            ui_state::forget(self.ui_state_path())
        };
        // A reset that *failed* leaves the old arrangement on disk and so
        // leaves Reset live: the trader has to be able to try again.
        self.session_mut().finish_reset(kept, forgotten);
        let bookmarks = self.session().bookmarks().len();
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "UI_STATE_FORGOTTEN",
            path = %self.ui_state_path().display(),
            forgotten,
            bookmarks_kept = bookmarks,
            favorites_kept = star_count,
            action = if forgotten { "open_on_config_defaults" } else { "workspace_kept" },
            "workspace reset"
        );
        DeskWritten {
            written: forgotten,
            note: Some(commit::reset_note(forgotten, bookmarks, stars_kept)),
        }
    }
}
