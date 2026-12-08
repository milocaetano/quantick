//! The settings panel's deterministic order-flow sample: the chart crate lays
//! it out, this resolves its surface from the theme and paints it.

use eframe::egui;
use quantick_chart::flow_scene::preview::{PreviewInput, preview};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, Palette};

use crate::scene_painter::{self, FontMeasure, flow_rect};

/// The preview's look, resolved once per draw from the theme's Bookmap
/// surface (or its lit twin).
struct PreviewLook {
    style: OrderflowRenderStyle,
    palette: Palette<quantick_appearance::PremultipliedRgba>,
    appearance: std::sync::Arc<crate::theme::Palette>,
}

impl PreviewLook {
    fn new(ctx: &egui::Context, config: &HeatmapConfig, lights: bool) -> Self {
        let surface = quantick_appearance::ChartSurface::pane(Some(lights));
        let appearance = crate::theme::surface(ctx, surface);
        let mut style =
            OrderflowRenderStyle::from_config(config, appearance.canvas().to_array()).sanitized();
        style.resolve_palette(config.palette, &appearance.resolved.orderflow);
        let palette = quantick_chart::flow_scene::heatmap::palette_of(&style);
        Self {
            style,
            palette,
            appearance,
        }
    }
}

/// Deterministic visual sample used by the settings panel and screenshot tests.
///
/// It demonstrates the exact painter vocabulary with fixed synthetic geometry,
/// so it works before a live snapshot is available.
pub(super) fn draw_preview(
    ui: &mut egui::Ui,
    config: &HeatmapConfig,
    lights: bool,
) -> egui::Response {
    let width = ui.available_width().clamp(0.0, 680.0);
    let desired = egui::vec2(width, crate::theme::get(ui.ctx()).label_space(196.0));
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let look = PreviewLook::new(ui.ctx(), config, lights);
    let appearance = &look.appearance;
    let chart = egui::Rect::from_min_max(
        rect.left_top() + egui::vec2(8.0, appearance.label_space(24.0)),
        rect.right_bottom()
            - egui::vec2(
                8.0,
                if config.show_legend {
                    appearance.label_space(30.0)
                } else {
                    8.0
                },
            ),
    );
    let prims = preview(
        PreviewInput {
            rect: flow_rect(rect),
            chart: flow_rect(chart),
            style: &look.style,
            palette: &look.palette,
            config,
            legend_gap: appearance.label_space(13.0),
        },
        &FontMeasure(ui.ctx(), appearance),
    );
    let painter = ui.painter().with_clip_rect(rect);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, appearance);
    response.on_hover_text(
        "Deterministic visual sample: green/red dots are confirmed trades; \
         a bright bite is aggression-aligned depletion; violet is an \
         unattributed L2 reduction.",
    )
}

#[cfg(test)]
mod surface_tests {
    use super::*;

    #[test]
    fn preview_uses_bookmap_surface_and_preserves_outer_light_ui() {
        let ctx = egui::Context::default();
        let mut appearance = quantick_appearance::Appearance::default();
        appearance.apply(quantick_appearance::LIGHT).unwrap();
        crate::theme::sync(&ctx, &appearance);
        let root = crate::theme::get(&ctx);
        let surface = crate::theme::bookmap(&ctx);
        let visuals = ctx.style().visuals.clone();
        let look = PreviewLook::new(&ctx, &HeatmapConfig::default(), false);
        assert_eq!(look.style.canvas_background, surface.canvas().to_array());
        assert_ne!(look.style.canvas_background, root.canvas().to_array());
        assert_eq!(
            look.palette.legend_text.to_array(),
            surface.resolved.orderflow.legend_text
        );
        assert_eq!(crate::theme::get(&ctx).canvas(), root.canvas());
        assert_eq!(ctx.style().visuals, visuals);
    }
}
