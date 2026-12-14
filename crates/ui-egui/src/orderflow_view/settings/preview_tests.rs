use super::*;

#[test]
fn preview_uses_bookmap_surface_and_preserves_outer_light_ui() {
    let ctx = egui::Context::default();
    let mut appearance = quantick_appearance::Appearance::default();
    appearance.apply(quantick_appearance::LIGHT).unwrap();
    crate::theme::sync(&ctx, &appearance);
    let root = crate::theme::get(&ctx);
    let surface = crate::theme::bookmap(&ctx);
    let visuals = ctx.global_style().visuals.clone();
    let look = PreviewLook::new(&ctx, &HeatmapConfig::default(), false);
    assert_eq!(look.style.canvas_background, surface.canvas().to_array());
    assert_ne!(look.style.canvas_background, root.canvas().to_array());
    assert_eq!(
        look.palette.legend_text.to_array(),
        surface.resolved.orderflow.legend_text
    );
    assert_eq!(crate::theme::get(&ctx).canvas(), root.canvas());
    assert_eq!(ctx.global_style().visuals, visuals);
}
