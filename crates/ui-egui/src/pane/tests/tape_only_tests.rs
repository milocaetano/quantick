//! Tape-only pane wiring for the forming-candle live strip.

use eframe::egui;

use crate::pane::ChartPane;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_session::pane_stack::TabPane;

#[test]
fn tape_only_reserves_no_forming_candle_volume_profile_strip() {
    use quantick_layers::{ChartLayer, LayerActions};

    let mut pane = ChartPane::flow(1, TICK.of(50), "TESTUSDT".to_owned());
    let capabilities = quantick_stores::config::FeedCapabilities {
        transport: true,
        traded_volume: true,
        ..quantick_stores::config::FeedCapabilities::none()
    };
    let mut effects = LayerActions::default();
    pane.set_layer_visible(ChartLayer::LiveStrip, true, &mut effects);
    let ordinary_width = pane.live_strip_width(capabilities);
    assert!(
        ordinary_width > 0.0,
        "ordinary charts retain their live profile"
    );
    pane.set_layer_visible(ChartLayer::TapeOnly, true, &mut effects);
    assert_eq!(
        pane.live_strip_width(capabilities),
        0.0,
        "the strip is the trail's, so the tape alone has none"
    );
    let rect = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1_000.0, 600.0));
    assert!(pane.plot_areas(rect, capabilities).live_strip.is_none());
    assert!(
        pane.layer_switched_on(ChartLayer::LiveStrip, &crate::style::ChartStyle::default()),
        "its switch is filed as it was"
    );
    pane.set_layer_visible(ChartLayer::TapeOnly, false, &mut effects);
    assert_eq!(pane.live_strip_width(capabilities), ordinary_width);
}
