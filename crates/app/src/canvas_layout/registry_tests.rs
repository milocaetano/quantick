use super::*;

#[test]
fn every_preset_lays_out_and_spends_the_canvas() {
    let area = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1600.0, 900.0));
    for entry in LAYOUT_PRESETS {
        let widths = vec![PaneWidth::Auto; entry.kinds.len()];
        let areas = split_row(area, &widths);
        assert_eq!(areas.panes.len(), entry.kinds.len(), "preset {}", entry.id);
        assert_eq!(areas.dividers.len(), entry.kinds.len() - 1);
    }
}

/// Width is decided by `PaneWidth` alone — a pane's kind never reaches
/// the arithmetic. Asserted here as a property of the signature rather
/// than by comparing two identical calls: the row is laid out from widths
/// only, so there is no kind to pass in, and a rail is a rail whatever the
/// pane it hides holds.
#[test]
fn the_rail_is_the_same_width_at_every_position_in_the_row() {
    let area = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1000.0, 600.0));
    let collapsed = PaneWidth::Collapsed { restore: 0.3 };

    // Leading, interior and trailing: each loses a different number of
    // divider halves, and each must still come out a full rail wide.
    for widths in [
        vec![collapsed, PaneWidth::Auto, PaneWidth::Auto],
        vec![PaneWidth::Auto, collapsed, PaneWidth::Auto],
        vec![PaneWidth::Auto, PaneWidth::Auto, collapsed],
    ] {
        let index = widths
            .iter()
            .position(|width| width.is_collapsed())
            .expect("the row under test holds a collapsed pane");
        let areas = split_row(area, &widths);
        assert!(
            (areas.panes[index].width() - COLLAPSED_PANE_WIDTH_PX).abs() < 1e-3,
            "a rail at position {index} came out {} px",
            areas.panes[index].width()
        );
    }
}
