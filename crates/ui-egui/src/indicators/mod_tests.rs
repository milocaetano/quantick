use super::*;
use quantick_chart::indicator_views::PaneSizing;
#[test]
fn enlarged_indicator_header_and_collapsed_strip_share_the_layout_budget() {
    for scale in [1.0, 2.0] {
        let theme = quantick_appearance::ResolvedTheme::parse(&format!(
            "version=1\nname='large'\n[typography.chart_label]\nsize={}\n",
            11.0 * scale
        ))
        .unwrap();
        let header = quantick_appearance::AxisMetrics::new(&theme.typography).indicator_header;
        let band = eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(400.0, 500.0),
        );
        let (_, slots) = split_panes_with_header(
            band,
            &[PaneSizing::Manual(150.0), PaneSizing::Collapsed],
            header,
        );
        let rect = pane_header_rect(slots[0].rect, false, slots[0].header_height);
        assert_eq!(rect.height(), 18.0 * scale);
        assert_eq!(slots[1].rect.height(), 20.0 * scale);
        assert!(
            rect.height()
                >= theme
                    .typography
                    .get(quantick_appearance::FontRole::ChartLabel)
                    .size
                    + 6.0
        );
    }
}
