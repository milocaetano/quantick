//! The window's desk writes: the frame facts egui reports. The write itself
//! is the arrangement adapter's (`ArrangementAdapter::commit_desk` in
//! `quantick_shell_runtime`), over the chrome the window lends.
use eframe::egui;
use quantick_workspace::workspace_commit::FrameFacts;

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
