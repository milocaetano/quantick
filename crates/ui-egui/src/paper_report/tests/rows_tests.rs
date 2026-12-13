//! Which palette the ledger rows resolve in: the one in scope where the
//! report window paints, not the axes'. Placement and colour per theme are
//! pinned by `quantick_paper::report::row_scene`'s goldens.

use crate::panel_test_support::ShowInRoot as _;
use quantick_appearance::{Appearance, LIGHT};

use super::super::rows::draw_more_row;
use super::*;
use crate::theme;

#[test]
fn the_rows_resolve_in_the_window_palette_not_the_axes() {
    let ctx = egui::Context::default();
    let mut appearance = Appearance::default();
    appearance.apply(LIGHT).unwrap();
    theme::sync(&ctx, &appearance);
    let (surface, axes) = (theme::bookmap(&ctx), theme::axes(&ctx));
    assert_ne!(
        surface.control(),
        axes.control(),
        "the palettes must disagree for this test to tell them apart"
    );
    let _scope = theme::scope(&ctx, surface.clone());
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show_in_root(ctx, |ui| _ = draw_more_row(ui, 40));
    });
    let plate = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            // The plate is the one rounded box; the panel's ground is square.
            egui::Shape::Rect(rect) if rect.corner_radius.nw > 0.0 => Some(rect.fill),
            _ => None,
        });
    assert_eq!(
        plate,
        Some(surface.control()),
        "the show-older plate in the palette in scope"
    );
}
