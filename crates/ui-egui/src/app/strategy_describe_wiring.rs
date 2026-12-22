//! The strategy conversation's window calls: one step on the focused chart
//! `quantick_shell_runtime::strategy_describe::Focused` reads and saves onto;
//! the conversation's decisions live in `quantick_ui_model::strategy_describe::conversation`.
use super::arrangement_host::ArrangementHost;
use crate::shell::EguiShell;
use crate::surfaces::Surfaces;
use quantick_control::error::ControlError;
use quantick_shell_runtime::strategy_describe::{Focused, Worker};
use quantick_ui_model::strategy_describe::{
    Intent, Model, State, Status,
    conversation::{self, Provider as _},
};

/// The conversation's window, lent to the workspace owners as their chrome.
pub(super) type DescribeSurface =
    crate::surfaces::Adapter<Model, crate::surfaces::strategy_describe::View>;

pub(super) fn dispatch(
    surface: &mut DescribeSurface,
    tabs: &mut ArrangementHost,
    intent: Intent,
) -> Result<Status, ControlError> {
    on_focused(surface, tabs, |state, worker, chart| {
        conversation::dispatch(state, worker, chart, intent)
    })
}

/// Before the surfaces draw: whether this pass presents the focused window,
/// the only pass whose buttons send.
pub(super) fn prepare(surfaces: &mut Surfaces, tabs: &ArrangementHost) {
    let windows = tabs.windows();
    surfaces.strategy_describe.view.ready = windows.presented() == windows.focused();
}

/// After the surfaces drew: drop a stale chart and deliver a finished reply.
pub(super) fn frame(surfaces: &mut Surfaces, tabs: &mut ArrangementHost) {
    let surface = &mut surfaces.strategy_describe;
    if surface.view.ready && surface.view.worker.available() {
        on_focused(surface, tabs, |state, worker, chart| {
            conversation::frame(state, worker, chart);
        });
    }
}

/// Run one conversation step on the focused chart, then open the window
/// beside the focused market window if the step asked for it.
fn on_focused<R>(
    surface: &mut DescribeSurface,
    tabs: &mut ArrangementHost,
    step: impl FnOnce(&mut State, &mut Worker, &mut Focused<'_, EguiShell>) -> R,
) -> R {
    let mut chart = Focused::new(tabs, surface.view.library.as_deref());
    let result = step(
        &mut surface.model_state,
        &mut surface.view.worker,
        &mut chart,
    );
    if chart.asked_open() {
        let focused = tabs.windows().focused();
        surface.view.open(super::native_windows::viewport(focused));
    }
    result
}
