//! The strategy conversation's window calls: one step on the focused chart
//! `quantick_shell_runtime::strategy_describe::Focused` reads and saves onto;
//! the conversation's decisions live in `quantick_ui_model::strategy_describe::conversation`.
use super::arrangement_host::ArrangementHost;
use crate::shell::EguiShell;
use crate::surfaces::Surfaces;
use quantick_control::error::ControlError;
use quantick_control_handlers::strategy_describe::DescribeOwner;
use quantick_control_wire::strategy_describe::{Command, Status as Wire};
use quantick_shell_runtime::strategy_describe::{Focused, Worker};
use quantick_ui_model::strategy_describe::{
    Effects, Intent, State, Status,
    conversation::{self, Provider as _},
};

impl DescribeOwner for super::workspace_calls::WorkspaceCalls<'_> {
    fn describe(&mut self, command: Command) -> Result<Wire, ControlError> {
        let intent = Intent::Command(command);
        dispatch(self.surfaces, &mut self.runtime.tabs, intent).map(Wire::from)
    }
}

pub(super) fn dispatch(
    surfaces: &mut Surfaces,
    tabs: &mut ArrangementHost,
    intent: Intent,
) -> Result<Status, ControlError> {
    on_focused(surfaces, tabs, |state, worker, chart| {
        conversation::dispatch(state, worker, chart, intent)
    })
}

pub(super) fn frame(surfaces: &mut Surfaces, tabs: &mut ArrangementHost, effect: Option<Effects>) {
    let surface = &mut surfaces.strategy_describe;
    if !surface.view.worker.available() || tabs.windows().presented() != tabs.windows().focused() {
        return;
    }
    let command = surface.view.command.take();
    let result = on_focused(surfaces, tabs, |state, worker, chart| {
        conversation::frame(state, worker, chart, command, effect)
    });
    if let Err(error) = result {
        let now = quantick_shell_runtime::metrics::instant_now();
        crate::surfaces::toast::note(&mut surfaces.toast, error.message, now);
    }
}

/// Run one conversation step on the focused chart, then open the window
/// beside the focused market window if the step asked for it.
fn on_focused<R>(
    surfaces: &mut Surfaces,
    tabs: &mut ArrangementHost,
    step: impl FnOnce(&mut State, &mut Worker, &mut Focused<'_, EguiShell>) -> R,
) -> R {
    let surface = &mut surfaces.strategy_describe;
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
