//! Default-off drawing demo stagers, timestamp projection, and drawing writes.
#![cfg(any(feature = "drawing-harness", test))]

use quantick_chart::geometry::PixelRect;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::state::BarKind;
use quantick_drawings::gesture::{ParkedHand, pane_key};
use quantick_drawings::{ChartPoint, DRAWING_TOOLS, DrawingBand, DrawingTool, Drawings, Px};
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::Model as _;
use quantick_ui_model::drawing_chrome::scenario::{
    self, Anchor, DraftPlan, Effect, GalleryPlan, Intent, Look, ProfilePlan,
};
use quantick_ui_model::drawing_chrome::{
    self as chrome, Model as ChromeModel, State as ChromeState,
};
use quantick_workspace::canvas_layout::CanvasLayout;

use crate::workspace_runtime::WorkspaceRuntime;

pub use quantick_ui_model::drawing_chrome::scenario::{
    ProfileFacts, ProfilePreparation, SeriesFacts,
};

const DEMO_OFF_SERIES_LEAD_MS: i64 = 3_600_000;

/// Tool resolution occurs only after the model consumes a ready request.
pub fn resolve_avwap(
    effect: Option<Effect>,
    lookup: impl FnOnce() -> Option<DrawingTool>,
) -> Option<(scenario::AvwapGeometry, DrawingTool)> {
    let Effect::Avwap(geometry) = effect? else {
        return None;
    };
    Some((geometry, lookup()?))
}

pub trait GalleryHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply_main(
        &self,
        target: &mut impl DrawingRecipient,
        phase: impl FnMut(Intent) -> Option<Effect>,
    ) -> Option<f32>;
    fn apply_bands(&self, target: &mut impl DrawingRecipient);
}

pub trait DraftHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient);
    fn hand(&self, chart: PixelRect) -> ParkedHand;
}

pub trait ProfileHost {
    fn project_times(&mut self, time: impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient);
    fn carries_inspector(&self) -> bool;
}

trait AnchorHost {
    fn project(&mut self, time: &mut impl FnMut(usize) -> Option<i64>);
    fn apply(&self, target: &mut impl DrawingRecipient) -> bool;
}

impl DraftHost for DraftPlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in &mut self.anchors {
            anchor.project(&mut time);
        }
    }
    fn apply(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.anchors {
            anchor.apply(target);
        }
    }
    fn hand(&self, chart: PixelRect) -> ParkedHand {
        let width = chart.right - chart.left;
        let height = chart.bottom - chart.top;
        ParkedHand {
            position: Px {
                x: chart.left + width * 0.5 + self.hand[0] * width,
                y: chart.top + height * 0.5 + self.hand[1] * height,
            },
            constrain: if self.constrain {
                quantick_drawings::Constrain::Level
            } else {
                quantick_drawings::Constrain::Free
            },
        }
    }
}

impl GalleryHost for GalleryPlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in self.anchors.iter_mut().chain(&mut self.bands) {
            anchor.project(&mut time);
        }
    }
    fn apply_main(
        &self,
        target: &mut impl DrawingRecipient,
        mut phase: impl FnMut(Intent) -> Option<Effect>,
    ) -> Option<f32> {
        for anchor in &self.anchors {
            let completed = anchor.apply(target);
            match phase(Intent::GalleryPlaced {
                tool: anchor.tool,
                completed,
                selected: target.selected(),
            }) {
                Some(Effect::KeepSelectedLocal) => target.scope_selected(false),
                Some(Effect::ShareSelected) => target.scope_selected(true),
                _ => {}
            }
        }
        if let Some(Effect::GallerySelection(Some(index))) = phase(Intent::GalleryFinished) {
            target.select(index);
            target.selected_center()
        } else {
            None
        }
    }
    fn apply_bands(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.bands {
            anchor.apply(target);
        }
    }
}

impl ProfileHost for ProfilePlan {
    fn project_times(&mut self, mut time: impl FnMut(usize) -> Option<i64>) {
        for anchor in &mut self.anchors {
            anchor.project(&mut time);
        }
    }
    fn apply(&self, target: &mut impl DrawingRecipient) {
        for anchor in &self.anchors {
            anchor.apply(target);
            if anchor.select_after {
                target.select(target.len().saturating_sub(1));
            }
        }
    }
    fn carries_inspector(&self) -> bool {
        self.select
    }
}

pub fn apply_recut_marker(
    target: &mut impl DrawingRecipient,
    first: Option<i64>,
    close: Option<f64>,
) {
    if let Some(first) = first
        && let Some(tool) = DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "horizontal-line")
    {
        let mut anchor = Anchor::new(tool, 0, 0.5, close.unwrap_or(1.0), Look::Default);
        anchor.point.time_ms = Some(first - DEMO_OFF_SERIES_LEAD_MS);
        let placed = anchor.apply(target);
        debug_assert!(placed, "a horizontal line completes on one anchor");
    }
}

/// The doubled tick count the recut demo retains, or `None` when the retained
/// parameter is not a whole count.
#[must_use]
pub fn demo_recut_count(parameter: rust_decimal::Decimal) -> Option<rust_decimal::Decimal> {
    use rust_decimal::prelude::ToPrimitive;
    let count = parameter.to_u64()?;
    Some(quantick_ui_model::drawing_chrome::scenario::recut_count(count).into())
}

impl AnchorHost for Anchor {
    fn project(&mut self, time: &mut impl FnMut(usize) -> Option<i64>) {
        self.point.time_ms = time(self.slot);
    }
    fn apply(&self, target: &mut impl DrawingRecipient) -> bool {
        let completed = target.place(self.tool, &self.band, self.point, self.look);
        if self.finish {
            target.finish()
        } else {
            completed
        }
    }
}

/// Only normal drawing-store operations; no pane, app or arbitrary callback.
pub trait DrawingRecipient {
    fn place(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        point: ChartPoint,
        look: Look,
    ) -> bool;
    fn finish(&mut self) -> bool;
    /// Show the selection on every timeframe, or keep it to its chart.
    fn scope_selected(&mut self, shared: bool);
    fn selected(&self) -> Option<usize>;
    fn select(&mut self, index: usize);
    fn selected_center(&self) -> Option<f32>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl DrawingRecipient for Drawings<DrawingTool> {
    fn place(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        point: ChartPoint,
        look: Look,
    ) -> bool {
        self.place_with(tool, band, point, |tool| {
            let mut payload = tool.default_payload();
            match look {
                Look::Profile { outline } => {
                    if let Some(profile) = payload
                        .as_any_mut()
                        .downcast_mut::<quantick_drawings::FrvpPayload>()
                    {
                        profile.outline_over_heatmap = outline;
                    }
                }
                Look::Avwap => {
                    if let Some(avwap) = payload
                        .as_any_mut()
                        .downcast_mut::<quantick_drawings::AvwapPayload>()
                    {
                        avwap.bands[1].on = true;
                    }
                }
                Look::Tool | Look::Default => {}
            }
            let style = match look {
                Look::Tool | Look::Avwap => tool.default_style(),
                Look::Default | Look::Profile { .. } => quantick_drawings::DrawingStyle::default(),
            };
            quantick_drawings::NewDrawing::explicit(style, payload)
        })
    }
    fn finish(&mut self) -> bool {
        self.finish_draft()
    }
    fn scope_selected(&mut self, shared: bool) {
        if let Some(drawing) = self.selected_mut() {
            drawing.set_all_timeframes(shared);
        }
    }
    fn selected(&self) -> Option<usize> {
        self.selected()
    }
    fn select(&mut self, index: usize) {
        self.select(Some(index));
    }
    fn selected_center(&self) -> Option<f32> {
        let points = &self.items().get(self.selected()?)?.points;
        (!points.is_empty())
            .then(|| points.iter().map(|point| point.bar).sum::<f32>() / points.len() as f32)
    }
    fn len(&self) -> usize {
        self.items().len()
    }
}

fn close<S: TabShell>(pane: &S::Pane, slot: usize) -> Option<f64> {
    pane.closed_bar(slot)
        .and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close))
}

fn series_facts<S: TabShell>(pane: &S::Pane, auto_range: Option<(f64, f64)>) -> SeriesFacts {
    SeriesFacts {
        slots: pane.slots(),
        last_close: close::<S>(pane, pane.slots().saturating_sub(1)),
        auto_range,
    }
}

fn samples_at(indicators: &IndicatorViews, slot: usize) -> Vec<(DrawingBand, f64)> {
    indicators
        .visible_panes()
        .filter_map(|view| {
            let value = view
                .columns
                .iter()
                .find_map(|column| column.get(slot).copied().filter(|v| v.is_finite()))?;
            Some((DrawingBand::Indicator(pane_key(view)), value))
        })
        .collect()
}

fn emit_scenario(state: &mut ChromeState, intent: Intent) -> Option<Effect> {
    ChromeModel::update(state, chrome::Intent::Scenario(intent)).take_scenario()
}

fn carry_selection(state: &mut ChromeState) {
    ChromeModel::update(state, chrome::Intent::CarrySelection);
}

/// Stage the drawing gallery demo (and optional recut) on the active tab's
/// flow pane.
pub fn stage_drawing_demo<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: &mut ChromeState,
    auto_range: Option<(f64, f64)>,
    chart_area: Option<PixelRect>,
) {
    if !chrome.scenario.gallery_requested() {
        return;
    }
    let slots = runtime.active_tab().flow_pane.slots();
    let tools = DRAWING_TOOLS;
    if !chrome.scenario.gallery_ready(slots, tools.len()) {
        return;
    }
    let pane = &runtime.active_tab().flow_pane;
    let series = series_facts::<S>(pane, auto_range);
    let samples = chrome
        .scenario
        .gallery_sample_slot(slots)
        .map_or_else(Vec::new, |slot| samples_at(&pane.indicators, slot));
    let Some(Effect::Gallery(mut plan)) = emit_scenario(
        chrome,
        Intent::GalleryReady {
            series,
            tools: tools.to_vec(),
            samples,
        },
    ) else {
        return;
    };
    if plan.shared == Some(true) {
        runtime
            .active_tab_mut()
            .set_layout(CanvasLayout::TimeAndFlow);
    }
    let pane = &mut runtime.active_tab_mut().flow_pane;
    plan.project_times(|slot| pane.slot_open_time(slot));
    let center = plan.apply_main(&mut pane.drawings, |intent| emit_scenario(chrome, intent));
    if let (Some(center), Some(chart)) = (center, chart_area) {
        pane.model
            .viewport
            .center_on_bar(center, chart.width(), slots);
    }
    plan.apply_bands(&mut pane.drawings);
    carry_selection(chrome);
    if chrome.scenario.recut_requested() {
        let tab = runtime.active_tab_mut();
        let pane = &mut tab.flow_pane;
        let first = pane.slot_open_time(0);
        let base = close::<S>(pane, 0);
        apply_recut_marker(&mut pane.drawings, first, base);
        let spec = *pane.spec.retained(BarKind::Tick);
        let recut = demo_recut_count(spec.parameter())
            .and_then(|value| spec.with_parameter("count", value).ok());
        if let Some(recut) = recut {
            pane.spec.retain(recut);
        }
        tab.apply_spec_changes();
        tab.apply_spec_changes();
    }
}

/// Stage the parked drawing-draft demo on the active tab's flow pane and
/// return the parked hand when placed.
pub fn stage_drawing_draft<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: &mut ChromeState,
    tool: Option<DrawingTool>,
    auto_range: Option<(f64, f64)>,
    chart_area: Option<PixelRect>,
) -> Option<ParkedHand> {
    chrome.scenario.draft_requested()?;
    let series = series_facts::<S>(&runtime.active_tab().flow_pane, auto_range);
    let Some(Effect::Draft(mut plan)) = emit_scenario(
        chrome,
        Intent::DraftReady {
            tool,
            chart_available: chart_area.is_some(),
            series,
        },
    ) else {
        return None;
    };
    let pane = &mut runtime.active_tab_mut().flow_pane;
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    chart_area.map(|chart| plan.hand(chart))
}

/// Stage the fixed-range volume profile demo, calling `deliver_prefix` when
/// the scenario asks for a synthetic history prefix first.
pub fn stage_frvp_demo<S: TabShell>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: &mut ChromeState,
    mut deliver_prefix: impl FnMut(&mut WorkspaceRuntime<S>, i64) -> bool,
) {
    let Some(request) = chrome.scenario.profile_requested() else {
        return;
    };
    let index = usize::from(request.stress);
    let slots = runtime.active_tab().pane_at(index).map(|pane| pane.slots());
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::frvp::TOOL_ID);
    match emit_scenario(
        chrome,
        Intent::PrepareProfile {
            slots,
            tool_available: tool.is_some(),
        },
    ) {
        Some(Effect::ProfilePreparation(ProfilePreparation::Ready)) => {}
        Some(Effect::ProfilePreparation(ProfilePreparation::Prefix { candles })) => {
            if !deliver_prefix(runtime, candles) {
                return;
            }
        }
        _ => return,
    }
    let Some(pane) = runtime.active_tab_mut().pane_at_mut(index) else {
        return;
    };
    let facts = ProfileFacts {
        slots: pane.slots(),
        prefix: pane.series.history_prefix.len(),
    };
    let Some(Effect::Profile(geometry)) = emit_scenario(chrome, Intent::ProfileReady(facts)) else {
        return;
    };
    let Some(tool) = tool else {
        return;
    };
    let price = close::<S>(pane, geometry.close_slot);
    let mut plan = geometry.plan(tool, price);
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    if plan.carries_inspector() {
        carry_selection(chrome);
    }
}

/// Stage the anchored VWAP demo on the active tab's flow pane.
pub fn stage_avwap_demo<S: TabShell>(runtime: &mut WorkspaceRuntime<S>, chrome: &mut ChromeState) {
    if !chrome.scenario.avwap_requested() {
        return;
    }
    let slots = runtime.active_tab().flow_pane.slots();
    let effect = emit_scenario(chrome, Intent::AvwapReady { slots });
    let Some((geometry, tool)) = resolve_avwap(effect, || {
        DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == quantick_drawings::avwap::TOOL_ID)
    }) else {
        return;
    };
    let pane = &mut runtime.active_tab_mut().flow_pane;
    let price = close::<S>(pane, geometry.slot);
    let mut plan = geometry.plan(tool, price);
    plan.project_times(|slot| pane.slot_open_time(slot));
    plan.apply(&mut pane.drawings);
    carry_selection(chrome);
}

#[cfg(test)]
#[path = "drawing_demo_tests.rs"]
mod tests;
