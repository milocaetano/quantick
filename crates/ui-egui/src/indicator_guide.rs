//! Price-hover guides owned by individual non-price indicator panes.

use eframe::egui;
use quantick_chart::indicator_scene::guide_scene;

use crate::{scene_painter, theme};

pub(crate) const LABEL: &str = "Mouse vertical line";

/// Blit the guide `quantick_chart` lays out at an already-resolved x, in the
/// pane's own surface palette.
pub(crate) fn paint(painter: &egui::Painter, rect: egui::Rect, x: f32) {
    let palette = theme::get(painter.ctx());
    let prims = guide_scene(scene_painter::flow_rect(rect), x, &palette.resolved);
    scene_painter::paint(painter, egui::Pos2::ZERO, &prims, &palette);
}

/// The menu and automated action both choose an explicit resulting state.
pub(crate) fn menu(response: &egui::Response, enabled: bool) -> Option<bool> {
    let mut next = None;
    response.context_menu(|ui| {
        let mut checked = enabled;
        if ui.checkbox(&mut checked, LABEL).changed() {
            next = Some(checked);
            ui.close_menu();
        }
    });
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_appearance::{Appearance, LIGHT};

    /// Which palette the guide resolves in: the pane's own surface, not the
    /// axes'. Placement and colour per theme are pinned by
    /// `quantick_chart::indicator_scene`'s guide goldens.
    #[test]
    fn the_guide_resolves_in_the_pane_surface_palette_not_the_axes() {
        let ctx = egui::Context::default();
        let mut appearance = Appearance::default();
        appearance.apply(LIGHT).unwrap();
        theme::sync(&ctx, &appearance);
        let (surface, axes) = (theme::bookmap(&ctx), theme::axes(&ctx));
        let faded = |palette: &theme::Palette| palette.text_muted().gamma_multiply(0.42);
        assert_ne!(
            faded(&surface),
            faded(&axes),
            "the palettes must disagree for this test to tell them apart"
        );
        let _scope = theme::scope(&ctx, surface.clone());
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 80.0));
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            paint(&ctx.layer_painter(egui::LayerId::background()), rect, 42.0);
        });
        let colours: Vec<_> = output
            .shapes
            .iter()
            .map(|clipped| match &clipped.shape {
                egui::Shape::LineSegment { stroke, .. } => stroke.color.clone(),
                other => panic!("the guide paints only dashes, not {other:?}"),
            })
            .collect();
        assert!(!colours.is_empty());
        assert!(
            colours
                .iter()
                .all(|colour| *colour == egui::epaint::ColorMode::Solid(faded(&surface)))
        );
    }
}
