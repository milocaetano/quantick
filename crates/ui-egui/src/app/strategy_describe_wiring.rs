//! The focused chart the strategy conversation reads and saves onto; the
//! conversation's decisions live in `quantick_ui_model::strategy_describe::conversation`.
use super::arrangement_host::ArrangementHost;
use crate::surfaces::Surfaces;
use quantick_control::error::ControlError;
use quantick_control_handlers::strategy_describe::DescribeOwner;
use quantick_control_wire::strategy_describe::{Command, Status as Wire};
use quantick_drawings::DrawingId;
use quantick_session::{
    pane_live_trade::drawing_region, script_draft, script_strategies::ScriptPlacement,
    strategies::TabStrategies,
};
use quantick_shell_runtime::strategy_describe::Worker;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::strategy_describe::{
    ChartFacts, Context, Effects, HistoricalClose, Intent, MAX_BARS, State, Status,
    conversation::{self, Chart, Provider as _},
};

impl DescribeOwner for super::workspace_calls::WorkspaceCalls<'_> {
    fn describe(&mut self, command: Command) -> Result<Wire, ControlError> {
        let intent = Intent::Command(command);
        dispatch(self.surfaces, &mut self.runtime.tabs, intent).map(Wire::from)
    }
}

/// The focused chart port, borrowed for one dispatch.
struct Focused<'a> {
    tabs: &'a mut ArrangementHost,
    library: Option<&'a std::path::Path>,
    opened: bool,
}

#[allow(
    clippy::expect_used,
    reason = "the focused market window always selects a live tab"
)]
fn focused_tab(tabs: &ArrangementHost) -> (u64, &crate::shell::Tab) {
    let windows = tabs.windows();
    windows
        .window(windows.focused())
        .and_then(|window| {
            let id = window.selected().0;
            tabs.by_id(id).map(|tab| (id, tab))
        })
        .expect("focused market window selects a live tab")
}

#[allow(
    clippy::expect_used,
    reason = "a pinned context was validated against a live tab before the call"
)]
fn pinned_tab<'a>(tabs: &'a ArrangementHost, context: &Context) -> &'a crate::shell::Tab {
    tabs.by_id(context.tab).expect("validated pinned tab")
}

#[allow(
    clippy::expect_used,
    reason = "a pinned context was validated against a live tab before the call"
)]
fn pinned_tab_mut<'a>(
    tabs: &'a mut ArrangementHost,
    context: &Context,
) -> &'a mut crate::shell::Tab {
    tabs.by_id_mut(context.tab).expect("validated pinned tab")
}

fn history(
    pane: &crate::pane::ChartPane,
    placement: ScriptPlacement<DrawingId>,
    live_only: bool,
) -> Vec<HistoricalClose> {
    let series = pane.series_read();
    let first_slot = if live_only { series.seam_slot() } else { 0 };
    script_draft::read_history(&series, first_slot, MAX_BARS, |slot| {
        placement
            .drawing()
            .and_then(|id| drawing_region(&pane.drawings, id, slot))
    })
}

impl Focused<'_> {
    fn pinned(&self, context: &Context) -> &crate::pane::ChartPane {
        pinned_tab(self.tabs, context).focused_pane()
    }
}

impl Chart for Focused<'_> {
    fn capture(&mut self) -> Context {
        let tabs = &*self.tabs;
        let (id, tab) = focused_tab(tabs);
        let pane = tab.focused_pane();
        let facts = ChartFacts {
            workspace: tabs.owner(),
            tab: id,
            pane: pane.id,
            market: (&tab.core.active.0, &tab.core.active.1),
            bars: pane.series.bar_config(),
            indicators: pane.indicators.all().iter().map(|v| &*v.label).collect(),
            drawings: &pane.drawings,
            closed_slots: pane.closed_slots(),
        };
        Context::assemble(facts, |placement| history(pane, placement, false))
    }
    fn shows(&self, context: &Context) -> bool {
        let (id, tab) = focused_tab(self.tabs);
        let pane = tab.focused_pane();
        context.matches_chart(
            self.tabs.owner(),
            id,
            pane.id,
            (&tab.core.active.0, &tab.core.active.1),
            &pane.series.bar_config(),
        )
    }
    fn opened(&mut self) {
        self.opened = true;
    }
    fn check_region(&self, context: &Context, drawing: DrawingId) -> Result<(), ModelError> {
        let pane = self.pinned(context);
        quantick_drawings::alert_geometry::check_arm(&pane.drawings, drawing, pane.closed_slots())
            .map_err(|err| ModelError::invalid(err.to_string()))
    }
    fn warm_history(&self, context: &Context) -> Vec<HistoricalClose> {
        history(self.pinned(context), context.placement, true)
    }
    fn store(&mut self, id: &str, source: &str) -> Result<(), ModelError> {
        let paths = quantick_shell_runtime::operator_home::operator_paths();
        let folder = self.library.unwrap_or_else(|| {
            std::path::Path::new(paths.strategies_dir.as_deref().unwrap_or("strategies"))
        });
        quantick_stores::script_library::ScriptLibrary::open(folder)
            .create_source(id, source)
            .map(drop)
            .map_err(ModelError::from)
    }
    fn strategies(&mut self, context: &Context) -> &mut TabStrategies<DrawingId> {
        &mut pinned_tab_mut(self.tabs, context).core.market.strategies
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
    step: impl FnOnce(&mut State, &mut Worker, &mut Focused<'_>) -> R,
) -> R {
    let surface = &mut surfaces.strategy_describe;
    let library = surface.view.library.as_deref();
    let mut chart = Focused {
        tabs,
        library,
        opened: false,
    };
    let result = step(
        &mut surface.model_state,
        &mut surface.view.worker,
        &mut chart,
    );
    if chart.opened {
        let focused = chart.tabs.windows().focused();
        surface.view.open(super::native_windows::viewport(focused));
    }
    result
}
