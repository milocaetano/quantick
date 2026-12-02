use super::*;

fn canvas() -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 900.0))
}

/// A column keeps the full width: stacking splits one axis only, exactly
/// as the row keeps the full height.
#[test]
fn stacking_never_narrows_a_pane() {
    let area = canvas();
    for count in 1..=MAX_CONTEXT_PANES {
        let areas = split_column(area, &vec![PaneWidth::Auto; count]);
        for pane in &areas.panes {
            assert_eq!(pane.left(), area.left());
            assert_eq!(pane.right(), area.right());
        }
    }
}
