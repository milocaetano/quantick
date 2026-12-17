//! The window's desk writes: the frame facts egui reports, and the one call
//! that runs a write — `WorkspaceFiles::commit` decides and writes over the
//! live window, the window shows the note it owes.
use super::arrangement_adapter::{ArrangementAdapter, ArrangementRead};
use crate::surfaces::replay_browser::ReplayBrowser;
use eframe::egui;
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::live_desk::LiveView;
use quantick_workspace::workspace_commit::{DeskWrite, FrameFacts};

/// The window size the workspace records and whether the window is closing.
///
/// **Per-frame cost**: two reads off the frame's input. The size is tracked
/// every frame rather than read at exit: by then the viewport is already
/// closing, and what a workspace remembers is the window the trader worked in.
pub(super) fn frame_facts(ctx: &egui::Context) -> FrameFacts {
    ctx.input(|input| {
        let viewport = input.viewport();
        let size = viewport
            .inner_rect
            .map(|rect| [rect.width(), rect.height()]);
        FrameFacts {
            size,
            closing: viewport.close_requested(),
        }
    })
}

impl ArrangementAdapter<'_> {
    /// Run `write` over the live window and toast its note; `true` once it
    /// reached the disk.
    pub(super) fn commit_desk(&mut self, replay_view: &ReplayBrowser, write: DeskWrite) -> bool {
        let live = LiveView {
            arrangement: ArrangementRead {
                tabs: self.tabs,
                config: self.config,
                toolrail: &self.toolrail.model_state,
                tz: self.tz,
                dock: &self.dock.model_state,
                show_perf: *self.show_perf,
                record_deals: *self.record_deals,
                history: self.history,
                inspector: &self.drawing_chrome.model_state.inspector,
            },
            replay: &replay_view.model_state,
        };
        let answer = self.workspace.files.commit(write, &live);
        if let Some(note) = answer.note {
            crate::surfaces::toast::note(self.toast, note, instant_now());
        }
        answer.written
    }
}
