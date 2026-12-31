//! The window hooks: a validation run's requested size, and a maximised
//! first frame. Compiled only with `harness` (or under test); the
//! composition root captures them beside the configuration.
#![cfg(any(feature = "harness", test))]

use eframe::egui;
pub(crate) use quantick_ui_model::window_hooks::WindowHooks;

impl From<WindowHooks> for WindowStartupState {
    fn from(hooks: WindowHooks) -> Self {
        Self {
            maximize: hooks.maximize(),
        }
    }
}

/// A window-manager command waiting for the first drawable frame.
#[derive(Default)]
pub(crate) struct WindowStartupState {
    maximize: bool,
}

impl WindowStartupState {
    /// Keep the first-frame command: the viewport builder's maximized flag is
    /// not honored beside inner_size on the supported eframe path.
    pub fn apply(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.maximize) {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "WINDOW_MAXIMIZE_AUTOSTART",
            action = "maximize",
            "QUANTICK_WINDOW_MAXIMIZED asked for the maximised layout"
        );
    }
}

quantick_feed::hooks::declare_hooks![
    /// `=WxH`: the size the window opens at, **not floored** — the window itself has no minimum any
    /// more, and this hook asks for exactly what it says, degenerate sizes included (`1x1` is a
    /// real request, and the state the layout is expected to survive rather than lay out in).
    /// Window size decides whether the indicator band has room for its panes and the time axis for
    /// its labels, so without this that whole class of defect is invisible to anything but a human
    /// dragging a corner. With it plus `QUANTICK_INDICATORS_AUTOSTART`, the collapsed-pane strip is
    /// reachable from a fresh launch.
    "QUANTICK_WINDOW_SIZE",
    /// `=1`: the window **maximised** on the first frame. Not a larger `QUANTICK_WINDOW_SIZE`:
    /// maximising is what the window manager does, and on Windows at a scale factor other than 1 it
    /// is the state where the platform hands the client size in physical pixels where points were
    /// due — the chart then lays out a third wider than its own surface and the toolbar's layer
    /// group, the price axis, the live strip and the dock rail are painted off the edge
    /// (`crates/platform/src/client_area.rs`). No size can reach that state, so without this hook
    /// the whole class of defect is invisible to anything but a human clicking the title bar. Pair
    /// with `QUANTICK_WINDOW_SIZE` to control what the window restores *down* to
    "QUANTICK_WINDOW_MAXIMIZED"
];

#[cfg(test)]
mod window_hook_tests;
