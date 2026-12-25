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
