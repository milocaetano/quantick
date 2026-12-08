use super::super::draw_frame::DrawFrame;
use super::{Contribution, Package};
use crate::{
    chart,
    indicators::{IndicatorView, IndicatorViews},
    scene_painter::{self, FontMeasure},
    theme,
};
use eframe::egui;
use quantick_chart::indicator_scene::{self as scene, PaneFrame, PlotWindow, PlotX};
use quantick_chart::indicator_views::pane_auto_range;
pub(super) const PACKAGE: Package = Package {
    layers: &[],
    contributions: &[
        Contribution::Overlay(overlays),
        Contribution::IndicatorPane(pane),
    ],
};
pub(in crate::pane) struct OverlayPass<'a, 'b> {
    pub frame: &'a DrawFrame<'b>,
    pub painter: &'a egui::Painter,
    pub plot_x: &'a PlotX<'b>,
    pub indicators: &'a IndicatorViews,
}
pub(in crate::pane) struct IndicatorPanePass<'a, 'b> {
    pub painter: &'a egui::Painter,
    pub frame: &'a PaneFrame<'b>,
    pub view: &'a mut IndicatorView,
    pub plot_x: &'a PlotX<'b>,
    pub start: usize,
    pub end: usize,
    pub partial_slot: Option<usize>,
}
fn overlays(pass: &mut OverlayPass<'_, '_>) {
    let &DrawFrame {
        scale,
        start,
        end,
        closed_total,
        prefix,
        closed,
        partial,
        partial_visible,
        ..
    } = pass.frame;
    // Slot -> (high_y, low_y) in pixels, for above/below-bar markers.
    let bar_extents = |slot: usize| -> Option<(f32, f32)> {
        let bar = if slot < prefix.len() {
            prefix.get(slot)
        } else if slot < closed_total {
            closed.get(slot - prefix.len())
        } else if slot == closed_total {
            partial
        } else {
            None
        }?;
        Some((
            scale.y(chart::to_f64(bar.high)),
            scale.y(chart::to_f64(bar.low)),
        ))
    };
    let window = PlotWindow {
        start,
        end,
        partial_slot: partial_visible.map(|_| closed_total),
    };
    let clip = pass.painter.clip_rect();
    let palette = theme::get(pass.painter.ctx());
    let measure = FontMeasure(pass.painter.ctx(), &palette);
    let overlays = pass.indicators.visible_overlays();
    let mut prims = scene::overlays_scene(
        overlays,
        pass.plot_x,
        &scale,
        window,
        (clip.top(), clip.bottom()),
        &bar_extents,
    );
    // Draw objects (lines/boxes/labels) share the overlays' paint slot:
    // after candles, before aggression bubbles.
    for view in pass.indicators.visible_overlays() {
        let objects = view.render_objects();
        let y_of = |v| scale.y(v);
        prims.extend(scene::objects_scene(
            objects,
            pass.plot_x,
            y_of,
            (start, end),
            &measure,
        ));
    }
    scene_painter::paint(pass.painter, egui::Pos2::ZERO, &prims, &palette);
}
fn pane(pass: &mut IndicatorPanePass<'_, '_>) {
    let auto = pane_auto_range(pass.view, pass.start, pass.end);
    pass.view.last_auto = auto;
    let range = auto.map(|auto| pass.view.scale.resolve(auto));
    let window = PlotWindow {
        start: pass.start,
        end: pass.end,
        partial_slot: pass.partial_slot,
    };
    let palette = theme::get(pass.painter.ctx());
    let measure = FontMeasure(pass.painter.ctx(), &palette);
    let layers = scene::pane_scene(pass.frame, pass.view, pass.plot_x, range, window, &measure);
    scene_painter::paint_layers(pass.painter, &layers);
}
