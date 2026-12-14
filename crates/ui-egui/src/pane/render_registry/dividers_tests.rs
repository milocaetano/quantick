//! Which palette the pane dividers resolve in: the pane's own surface, not the
//! axes'. Placement and colour per theme are pinned by
//! `quantick_chart::divider_scene`'s goldens.
use super::{DividerPass, RenderRegistry, dividers::PACKAGE};
use crate::panel_test_support::TestPass as _;
use eframe::egui;
use quantick_appearance::{Appearance, LIGHT};

#[test]
fn the_seam_resolves_in_the_pane_surface_palette_not_the_axes() {
    let ctx = egui::Context::default();
    let mut appearance = Appearance::default();
    appearance.apply(LIGHT).unwrap();
    crate::theme::sync(&ctx, &appearance);
    let (surface, axes) = (crate::theme::bookmap(&ctx), crate::theme::axes(&ctx));
    assert_ne!(
        surface.seam_label(),
        axes.seam_label(),
        "the palettes must disagree for this test to tell them apart"
    );
    let _scope = crate::theme::scope(&ctx, surface.clone());
    let registry = RenderRegistry::new(&[PACKAGE]).unwrap();
    let viewport = crate::viewport::Viewport::new();
    let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
        let painter = ctx.layer_painter(egui::LayerId::background());
        registry.seam(&mut DividerPass {
            painter: &painter,
            pane: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 100.0)),
            total: 50,
            candle_width: viewport.candle_width(),
            viewport: &viewport,
            seam: 40,
            boundary: None,
            bars: &[],
            gaps: &[],
        });
    });
    let caption = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "venue" => {
                Some(text.galley.job.sections[0].format.color)
            }
            _ => None,
        });
    assert_eq!(caption, Some(surface.seam_label()));
}
