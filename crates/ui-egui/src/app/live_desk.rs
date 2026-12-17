//! The window's desk writes: the frame facts egui reports, and the one call
//! that runs a write — `WorkspaceFiles::commit` decides and writes over the
//! live window, the window shows the note it owes.
use super::arrangement_adapter::{ArrangementAdapter, ArrangementRead};
use crate::surfaces::replay_browser::ReplayBrowser;
use eframe::egui;
use quantick_shell_runtime::layout_adapter::LayoutChrome as _;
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

/// Run `write` over the live window and toast its note; `true` once it
/// reached the disk.
pub(super) fn commit_desk(
    adapter: &mut ArrangementAdapter<'_>,
    replay_view: &ReplayBrowser,
    write: DeskWrite,
) -> bool {
    let chrome = &adapter.chrome;
    let live = LiveView {
        arrangement: ArrangementRead {
            tabs: adapter.tabs,
            config: adapter.config,
            toolrail: &chrome.toolrail.model_state,
            tz: adapter.tz,
            dock: &chrome.dock.model_state,
            show_perf: *adapter.show_perf,
            record_deals: *adapter.record_deals,
            history: adapter.history,
            inspector: &chrome.layout.drawing_chrome.model_state.inspector,
        },
        replay: &replay_view.model_state,
    };
    let answer = adapter.workspace.files.commit(write, &live);
    if let Some(note) = answer.note {
        adapter.chrome.note(note, instant_now());
    }
    answer.written
}
