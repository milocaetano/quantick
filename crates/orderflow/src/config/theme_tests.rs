use super::*;
fn luminance(rgb: [u8; 3]) -> f32 {
    0.2126 * f32::from(rgb[0]) + 0.7152 * f32::from(rgb[1]) + 0.0722 * f32::from(rgb[2])
}

#[test]
fn every_theme_moves_from_dark_to_bright() {
    for theme in [
        HeatmapTheme::Bookmap,
        HeatmapTheme::HighContrast,
        HeatmapTheme::ColorBlind,
    ] {
        let dark = thermal_rgb(theme, 0.0);
        let middle = thermal_rgb(theme, 0.55);
        let bright = thermal_rgb(theme, 1.0);
        assert!(
            luminance(dark) < luminance(middle),
            "{theme:?} dark={dark:?} middle={middle:?}",
        );
        assert!(
            luminance(middle) < luminance(bright),
            "{theme:?} middle={middle:?} bright={bright:?}",
        );
    }
}

#[test]
fn thermal_ramp_clamps_invalid_and_out_of_range_values() {
    assert_eq!(
        thermal_rgb(HeatmapTheme::Bookmap, -10.0),
        BOOKMAP_RAMP[0].rgb
    );
    assert_eq!(
        thermal_rgb(HeatmapTheme::Bookmap, 10.0),
        BOOKMAP_RAMP.last().unwrap().rgb
    );
    assert_eq!(
        thermal_rgb(HeatmapTheme::Bookmap, f32::NAN),
        BOOKMAP_RAMP[0].rgb
    );
}

#[test]
fn bookmap_ramp_spans_black_to_warm_white_through_green() {
    // The refined Bookmap ramp starts at pure black so quiet liquidity
    // fades into the canvas, and ends warm-white for the strongest walls.
    assert_eq!(thermal_rgb(HeatmapTheme::Bookmap, 0.0), [0, 0, 0]);
    let top = thermal_rgb(HeatmapTheme::Bookmap, 1.0);
    assert!(top.iter().all(|&channel| channel > 220), "top={top:?}");
    // It passes through a green phase (restored versus the older ramp, which
    // jumped cyan straight to yellow), so mid magnitudes stay separable.
    let mid_high = thermal_rgb(HeatmapTheme::Bookmap, 0.70);
    assert!(
        mid_high[1] > mid_high[0] && mid_high[1] > mid_high[2],
        "expected a green-dominant phase, got {mid_high:?}",
    );
}

#[test]
fn strong_walls_converge_to_same_brightness_on_both_sides() {
    for theme in [
        HeatmapTheme::Bookmap,
        HeatmapTheme::HighContrast,
        HeatmapTheme::ColorBlind,
    ] {
        assert_eq!(
            resting_rgb(theme, BookSide::Bid, 1.0),
            resting_rgb(theme, BookSide::Ask, 1.0)
        );
    }
}

#[test]
fn render_style_sanitizes_non_finite_geometry() {
    let style = OrderflowRenderStyle {
        heat_opacity: f32::NAN,
        min_cell_height: f32::INFINITY,
        edge_glow: -1.0,
        bubbles: BubbleStyle {
            min_radius: f32::NAN,
            max_radius: -4.0,
            label_min_radius: f32::NAN,
            ..BubbleStyle::default()
        },
        legend_max_width: f32::NAN,
        ..OrderflowRenderStyle::default()
    }
    .sanitized();
    assert_eq!(style.heat_opacity, 1.0);
    assert_eq!(style.min_cell_height, 1.5);
    assert_eq!(style.edge_glow, 0.0);
    assert!(style.bubbles.min_radius.is_finite());
    assert!(style.bubbles.max_radius >= style.bubbles.min_radius);
    assert!(style.bubbles.label_min_radius.is_finite());
    assert!(style.legend_max_width.is_finite());
}
