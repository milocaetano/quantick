//! Stable dock vocabulary and pointer hit testing for app callers.
pub use quantick_workspace::dock::DockTab;
#[cfg(test)]
pub(crate) use quantick_workspace::dock::{DOCK_MAX_WIDTH, DOCK_MIN_WIDTH};

use eframe::egui;
use quantick_ui_model::dock::State;
/// Whether the pointer is on the dock — its strip or its open body, where
/// they were last laid out. Read before the dock draws: Del there is the
/// dock's (the Trades ledger deletes a session with it), not the chart's.
#[must_use]
pub fn holds_pointer(dock: &State, ctx: &egui::Context, alerts_open: bool) -> bool {
    let Some(pointer) = ctx.pointer_latest_pos() else {
        return false;
    };
    let viewport = ctx.viewport_id();
    let body = dock
        .tab()
        .filter(|_| dock.visible())
        .map(|tab| egui::Id::unique((viewport, "dock_body", tab.index())));
    [
        dock.visible()
            .then(|| egui::Id::unique((viewport, "dock_strip"))),
        body,
        alerts_open.then(|| egui::Id::unique((viewport, "alerts_manager_panel"))),
    ]
    .into_iter()
    .flatten()
    .filter_map(|id| panel_rect(ctx, id))
    .any(|rect| rect.contains(pointer))
}

/// Note where the panel `id` was laid out. egui 0.38 keys a panel's state by
/// its parent `Ui`, not by its id, so [`holds_pointer`] reads this instead.
pub(crate) fn note_panel(ctx: &egui::Context, id: egui::Id, rect: egui::Rect) {
    ctx.data_mut(|data| data.insert_temp(id.with("laid_out"), rect));
}

/// Where the panel `id` was last laid out, outer edge, if it ever was.
pub(crate) fn panel_rect(ctx: &egui::Context, id: egui::Id) -> Option<egui::Rect> {
    ctx.data(|data| data.get_temp(id.with("laid_out")))
}
