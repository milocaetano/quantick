//! The registered script panel is silent while no script is open.
use crate::surfaces::{Surface, SurfaceEnv, SurfaceResponse, Surfaces};
use std::time::Instant;

#[test]
fn a_closed_script_panel_draws_and_asks_nothing() {
    let mut panel = Surfaces::default().script_editor;
    assert!(panel.supports_pass(quantick_ui_model::Slot::Overlay));
    let (ctx, env) = (
        eframe::egui::Context::default(),
        SurfaceEnv::quiet(Instant::now()),
    );
    assert_eq!(panel.draw(&ctx, &env), SurfaceResponse::default());
}
