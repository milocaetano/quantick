//! Replay transport, history back-fill, alarms, and the pointer a harness
//! scripts.
//!
//! Two owners share the file because they share a frame phase, not a
//! subject. [`AlertState`] is the alarm sink and the one rule about it: a
//! sound that did not reach the trader is reported, never assumed. The
//! [`Harness`] methods park and drive the scripted pointer. The hooks that
//! script the tab itself are `quantick_shell_runtime::tab_hooks`.
#[cfg(any(feature = "harness", test))]
use eframe::egui;

#[cfg(any(feature = "harness", test))]
use crate::harness::Harness;
#[cfg(any(feature = "harness", test))]
use crate::pane::ChartPane;
#[cfg(any(feature = "harness", test))]
use crate::scene_painter::EguiRect;

#[cfg(any(feature = "harness", test))]
use quantick_ui_model::harness::ContextMenuPane;

#[cfg(any(feature = "harness", test))]
use super::arrangement_host::ArrangementHost;

pub(super) use quantick_alerts::delivery::AlertState;

/// Where a scripted right-click should land to reach `pane`'s menu on
/// `flow`, the active tab's flow pane: `quantick_ui_model`'s rule over the
/// geometry its draw published.
#[cfg(any(feature = "harness", test))]
pub(crate) fn context_menu_point(pane: ContextMenuPane, flow: &ChartPane) -> Option<egui::Pos2> {
    let frame = &flow.frame;
    let [x, y] = quantick_ui_model::harness::context_menu_point(
        pane,
        quantick_ui_model::harness::MenuTargets {
            price_gutter: frame.price_gutter,
            time_strip: frame.time_strip,
            indicator_center: flow.first_indicator_pane_center().map(Into::into),
            chart: frame.chart_rect,
            lane_divider_x: frame.lane_divider_x,
        },
    )?;
    Some(egui::pos2(x, y))
}

#[cfg(any(feature = "harness", test))]
fn active_tab_of(tabs: &mut ArrangementHost) -> &mut crate::shell::Tab {
    let index = tabs.active_index();
    tabs.runtime_mut(index)
}

#[cfg(any(feature = "harness", test))]
impl Harness {
    /// Where `QUANTICK_POINTER` puts the mouse this frame, in window points.
    ///
    /// Resolved against the *drawing* area rather than the whole chart, so a
    /// fraction means a place among the candles whatever share of the canvas
    /// the live lane has taken, and against `flow` — the active tab's flow
    /// pane — for the same reason [`context_menu_point`]
    /// does: one canvas per capture. `None` until the pane has drawn once:
    /// there is no candle area to be a fraction of before then, and guessing
    /// one would park the pointer somewhere the author did not ask for.
    pub(crate) fn scripted_pointer_pos(&self, flow: &ChartPane) -> Option<egui::Pos2> {
        let [fx, fy] = self.pointer()?;
        let candles =
            crate::bands::drawing_area(flow.frame.chart_rect?.egui(), flow.frame.candles_right);
        Some(egui::pos2(
            candles.left() + fx * candles.width(),
            candles.top() + fy * candles.height(),
        ))
    }

    /// Deliver the parked pointer, every frame it is parked, and the stress
    /// run's scripted hand when `QUANTICK_STRESS_INPUT` armed one.
    pub(crate) fn push_scripted_input(
        &mut self,
        tabs: &mut ArrangementHost,
        raw_input: &mut egui::RawInput,
    ) {
        let tab = active_tab_of(tabs);
        tab.paper.push_report_scroll_probe(raw_input);
        let flow = &tab.flow_pane;
        if let Some(position) = self.scripted_pointer_pos(flow) {
            raw_input.events.push(egui::Event::PointerMoved(position));
        }
        if let Some(stress) = self.stress_input.as_mut() {
            stress.drive(flow, raw_input);
        }
    }
}
