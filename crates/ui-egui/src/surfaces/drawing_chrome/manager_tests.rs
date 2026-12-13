use super::*;

const CHART: egui::Rect =
    egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(900.0, 650.0));

/// The window opens beside the button that opened it, in every dock —
/// a list that appeared in a fixed corner would be nowhere near the hand.
#[test]
fn the_manager_opens_beside_the_rail_in_every_dock() {
    let ctx = egui::Context::default();
    let top = target_position(&ctx, Some(CHART), ToolboxDock::Top).expect("a chart");
    let left = target_position(&ctx, Some(CHART), ToolboxDock::Left).expect("a chart");
    assert_eq!(
        top, left,
        "a top rail and a left rail share a leading corner"
    );
    assert_eq!(top, egui::pos2(112.0, 62.0), "one gap inboard of the chart");
    let bottom = target_position(&ctx, Some(CHART), ToolboxDock::Bottom).expect("a chart");
    assert!(
        bottom.y > top.y,
        "a bottom rail opens the list at the bottom, where the button is"
    );
    assert!(CHART.contains(bottom), "and never outside the chart");
}

/// No laid-out chart, no placement — the window falls back to its own
/// default rather than being put at an invented pixel.
#[test]
fn without_a_chart_there_is_no_placement() {
    let ctx = egui::Context::default();
    assert_eq!(target_position(&ctx, None, ToolboxDock::Left), None);
}
