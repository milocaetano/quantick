//! Which palette the equity curve resolves in: the one in scope where the
//! report window paints, not the axes'. Placement and colour per theme are
//! pinned by `quantick_paper::report::curve_scene`'s goldens.

use crate::panel_test_support::ShowInRoot as _;
use quantick_appearance::{Appearance, LIGHT};
use quantick_paper::report::{LoadedHistory, ReportPeriod};

use super::super::curve::draw_equity_curve;
use super::*;
use crate::theme;

#[test]
fn the_curve_resolves_in_the_window_palette_not_the_axes() {
    let ctx = egui::Context::default();
    let mut appearance = Appearance::default();
    appearance.apply(LIGHT).unwrap();
    theme::sync(&ctx, &appearance);
    let (surface, axes) = (theme::bookmap(&ctx), theme::axes(&ctx));
    assert_ne!(
        surface.text_primary(),
        axes.text_primary(),
        "the palettes must disagree for this test to tell them apart"
    );
    let history = LoadedHistory {
        rows: vec![
            row("X", None, trade_at(1_000, 5)),
            row("X", None, trade_at(2_000, -3)),
        ],
        files: 1,
        unreadable_files: 0,
        problem_rows: 0,
        sessions: Default::default(),
    };
    let utc = TzOffset::new(0);
    let view = ReportView::cut(
        &history,
        ReportPeriod::All,
        SourceFilter::All,
        &Default::default(),
        utc,
    );
    let _scope = theme::scope(&ctx, surface.clone());
    let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show_in_root(ctx, |ui| draw_equity_curve(ui, &view, 160.0));
    });
    let line = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Path(path) if path.stroke.width == 1.5 => Some(path.stroke.color.clone()),
            _ => None,
        });
    assert_eq!(
        line,
        Some(egui::epaint::ColorMode::Solid(surface.text_primary())),
        "the equity line in the palette in scope"
    );
}
