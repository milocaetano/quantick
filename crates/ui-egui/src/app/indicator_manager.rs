//! The window's side of the indicator manager: the legend's painting.
//!
//! State and decisions live in `quantick_ui_model::indicator_manager`; the
//! window lends panes, applies the outcomes and sends to the workers.

use crate::scene_painter::EguiRect;
use eframe::egui;

use crate::indicator_legend;
use crate::pane::ChartPane;
use crate::pane::PaneSide;
use quantick_ui_model::indicator_settings::State as SettingsState;

pub(super) use quantick_ui_model::indicator_layout::IndicatorEdit;
pub(super) use quantick_ui_model::indicator_manager::IndicatorManager as IndicatorState;

/// Draw one pane; the caller applies actions only after all panes draw.
pub(super) fn draw_legend(
    settings: &SettingsState,
    ctx: &egui::Context,
    pane: &mut ChartPane,
    (tab, side): (u64, PaneSide),
    visible: bool,
    position_open: bool,
) -> Vec<indicator_legend::LegendAction> {
    pane.frame.indicator_legend = None;
    if !visible {
        return Vec::new();
    }
    let Some(mut rect) = pane.frame.chart_area.map(EguiRect::egui) else {
        return Vec::new();
    };
    rect.min.y +=
        indicator_legend::hud_offset_px(pane.paper_hud_anchor().is_some() && position_open);
    let preview = settings
        .dialog()
        .filter(|dialog| dialog.previewed && dialog.target.tab == tab && dialog.target.side == side)
        .map(|dialog| dialog.target.slot);
    let (actions, footprint) = indicator_legend::draw(
        ctx,
        pane.id,
        rect,
        pane.indicators.all(),
        preview,
        pane.legend_collapsed,
    );
    pane.frame.indicator_legend = footprint.map(crate::scene_painter::pixel_rect);
    actions
}

#[cfg(test)]
#[path = "tests/indicator_manager_tests.rs"]
mod tests;
