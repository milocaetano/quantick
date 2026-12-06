//! The rail's launch wiring that needs egui; the hooks' grammar is owned by
//! `quantick_ui_model::tool_rail::launch_env`.
use super::*;
use quantick_ui_model::tool_rail::launch_env::RailLaunch;

#[test]
fn a_pending_flyout_can_be_rearmed_after_unknown_family_retry() {
    let mut rail = ToolRail::new_rail();
    let ctx = egui::Context::default();
    rail.model_state.apply_launch(RailLaunch::capture(|name| {
        (name == "QUANTICK_TOOLBOX_FLYOUT").then(|| "unknown".into())
    }));
    rail.launch_draw_for_test(&ctx, egui::vec2(2000.0, 2000.0));
    assert_eq!(rail.launch_pending_for_test().1, Some("unknown"));
    rail.model_state.apply_launch(RailLaunch::capture(|name| {
        (name == "QUANTICK_TOOLBOX_FLYOUT").then(|| "lines".into())
    }));
    assert_eq!(rail.launch_pending_for_test().1, Some("lines"));
    rail.launch_draw_for_test(&ctx, egui::vec2(2000.0, 2000.0));
    assert_eq!(rail.launch_pending_for_test().1, None);
    assert_eq!(rail.launch_rendered_for_test().2, Some("lines"));
}
