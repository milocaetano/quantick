//! Headless demo-staging operations for `scenario-harness` builds.
#![cfg(any(feature = "scenario-harness", test))]

use quantick_alerts::delivery::AlertSink;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::DrawingId;
use quantick_session::tab_shell::TabShell;
use quantick_strategy::anchors::AlarmMark;
use quantick_strategy::presets::StoredPreset;
use quantick_ui_model::Model as _;
use quantick_ui_model::drawing_chrome::{
    Intent as ChromeIntent, Model as ChromeModel, State as ChromeState,
};
use quantick_ui_model::harness::StrategyDemoMode;
use quantick_ui_model::harness::strategy_demo::{self, DEMO_REGION, Finish};

use crate::workspace_runtime::WorkspaceRuntime;

/// Popup request returned when the strategy demo asks for the arming popup.
pub struct StrategyPopupOpen {
    pub tab: u64,
    pub side: PaneSide,
    pub drawing: DrawingId,
    pub form: Box<StoredPreset>,
    pub sound_picker: bool,
}

/// Outcome of one frame's strategy-demo staging pass.
pub enum StrategyStageOutcome {
    /// Not enough bars yet; keep the hook armed for a later frame.
    Pending,
    /// The rectangle tool is unavailable; consume the hook without staging.
    Unavailable,
    /// The demo rectangle (and optional strategy/badge) was staged.
    Staged { popup: Option<StrategyPopupOpen> },
}

/// Stage the `QUANTICK_STRATEGY_DEMO` rectangle and armed instance on the
/// active tab's flow pane.
pub fn stage_strategy_demo<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: &mut ChromeState,
    mode: StrategyDemoMode,
    alerts: &mut dyn AlertSink,
) -> StrategyStageOutcome {
    let pane = &mut runtime.active_tab_mut().flow_pane;
    let closed = pane.closed_slots();
    let newest = closed.checked_sub(1).and_then(|slot| pane.closed_bar(slot));
    let close = newest.and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close));
    let Some(plan) = strategy_demo::plan(mode, closed, close) else {
        return StrategyStageOutcome::Pending;
    };
    let Some(rectangle) = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::RECTANGLE_TOOL_ID)
    else {
        return StrategyStageOutcome::Unavailable;
    };
    for point in plan.points(|slot| pane.slot_open_time(slot)) {
        pane.drawings.place_with(
            rectangle,
            &quantick_drawings::DrawingBand::Price,
            point,
            |tool| {
                quantick_drawings::NewDrawing::explicit(Default::default(), tool.default_payload())
            },
        );
    }
    let index = pane.drawings.items().len().saturating_sub(1);
    pane.drawings.rename_at(index, DEMO_REGION);
    let drawing_id = pane.drawings.items()[index].id;
    if let Some(name) = plan.armed_as {
        let active_index = runtime.tabs.active_index();
        let _ = runtime
            .tabs
            .runtime_mut(active_index)
            .arm_strategy_instance(
                alerts,
                PaneSide::Flow,
                drawing_id,
                &plan.form,
                name.to_owned(),
            );
    }
    let (pane, strategies) = runtime
        .active_tab_mut()
        .pane_with_strategies(PaneSide::Flow);
    let drawing = pane.drawings.index_of(drawing_id);
    let mut popup = None;
    match plan.finish {
        Finish::Armed => {}
        Finish::PreviewBadge => {
            if let Some(instance) = strategies.anchors.for_drawing_mut(drawing_id) {
                instance.mark = AlarmMark::Preview;
            }
        }
        Finish::EndAt { behind_bar } => {
            if let Some(index) = drawing {
                for point in &mut pane.drawings.items_mut()[index].points {
                    point.bar = point.bar.min(behind_bar);
                }
            }
        }
        Finish::OffSeries => {
            if let Some(index) = drawing {
                pane.drawings.items_mut()[index].off_series = true;
            }
        }
        Finish::Popup { sound_picker } => {
            popup = Some(StrategyPopupOpen {
                tab: runtime.tabs.active_id(),
                side: PaneSide::Flow,
                drawing: drawing_id,
                form: Box::new(plan.form),
                sound_picker,
            });
        }
    }
    if !matches!(plan.finish, Finish::Armed | Finish::Popup { .. }) {
        let pane = runtime.active_tab_mut().pane_mut(PaneSide::Flow);
        pane.drawings.select(None);
    }
    ChromeModel::update(chrome, ChromeIntent::CarrySelection);
    StrategyStageOutcome::Staged { popup }
}
