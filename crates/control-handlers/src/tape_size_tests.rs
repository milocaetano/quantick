use super::*;
use quantick_orderflow::BubbleSizeReference;
use rust_decimal::Decimal;

#[test]
fn fixed_native_display_reference_is_observable_without_relabeling_grouping() {
    let mut config = HeatmapConfig::default();
    config.live_lane.tape_only = true;
    config.live_lane.stable_size = true;
    config.volume_dots.enabled = true;
    config.volume_dots.auto_full = false;
    config.volume_dots.full_quantity = 1.0;
    config.bubbles.size_reference = BubbleSizeReference::Fixed;
    config.bubbles.size_reference_quantity = 8.0;
    let snapshot = |config: &HeatmapConfig| {
        BubblesStateSnapshot::from_config(config, Decimal::ZERO, None, &[], None, Vec::new())
    };
    assert_eq!(
        snapshot(&config).tape_display_full_quantity,
        Some(canonical_decimal(Decimal::from(8)))
    );
    assert_eq!(config.volume_dots.full_quantity, 1.0);
    let fixed = config.clone();
    for legacy in 0..5 {
        let mut config = fixed.clone();
        match legacy {
            0 => config.live_lane.stable_size = false,
            1 => config.volume_dots.auto_full = true,
            2 => config.bubbles.size_reference = BubbleSizeReference::VisibleP99,
            3 => config.volume_dots.enabled = false,
            _ => {
                config.bubbles.viewport_scale = Some(quantick_orderflow::ViewportBubbleScale {
                    x_units_per_pixel: 200.0,
                    price_units_per_pixel: 1.0,
                })
            }
        }
        assert_eq!(snapshot(&config).tape_display_full_quantity, None);
    }
}
