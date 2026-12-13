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
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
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
