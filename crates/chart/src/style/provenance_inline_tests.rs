use super::*;
#[test]
fn inherited_grid_tracks_surfaces_and_preserves_authored_settings() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let dark = ResolvedTheme::default();
    let mut style = ChartStyle::default();
    style.canvas.grid_opacity = 0.37;
    style.canvas.grid_enabled = false;
    for (surface, grid, background) in [
        (&light, [186, 187, 187], [255, 255, 255]),
        (light.bookmap(), [35, 41, 54], [37, 47, 55]),
        (&dark, [35, 41, 54], [19, 23, 34]),
    ] {
        style.apply_theme(surface);
        assert_eq!(style.canvas.grid, grid);
        assert_eq!(style.canvas.background, background);
        assert_eq!(style.canvas.grid_opacity, 0.37);
        assert!(!style.canvas.grid_enabled);
    }
    style.canvas.grid = [222, 222, 222];
    style.ownership.grid = Inheritance::Explicit;
    for surface in [&light, light.bookmap(), &dark] {
        style.apply_theme(surface);
        assert_eq!(style.canvas.grid, [222, 222, 222]);
    }
}
#[test]
fn theme_opacity_changes_fresh_fills_but_preserves_authored_modes_and_presets() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let dark = ResolvedTheme::default();
    let mut style = ChartStyle::default();
    style.candles.wick_width = 3.0;
    style.apply_theme(&light);
    assert_eq!(
        style.candles.resolved(true, false).fill,
        Some([76, 175, 80, 255])
    );
    assert_eq!(
        style.candles.resolved(false, false).fill,
        Some([0, 0, 0, 255])
    );
    assert_eq!(style.candles.wick_width, 3.0);
    style.apply_theme(&dark);
    assert_eq!(style.candles.fill_opacity, 0.20);
    style.candles.body_mode = super::super::CandleBodyMode::OutlineOnly;
    style.apply_theme(&light);
    assert_eq!(style.candles.resolved(true, false).fill, None);
    for preset in CandlePreset::ALL {
        style.apply_preset(preset);
        style.apply_theme(&light);
        assert_eq!(style.candles, preset.style());
        assert_eq!(style.ownership.fill_opacity, Inheritance::Explicit);
    }
}
/// The still-forming bar is the side colour at the style's forming
/// opacity, through the one path both themes take: Light's grey forming
/// bar is its black bear fill, opaque at rest, at Dark's 0.62. Its
/// contour and wick are Light's black, faded by the same factor.
#[test]
fn light_forming_bar_is_the_side_colour_at_the_forming_opacity_dark_uses() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let dark = ResolvedTheme::default();
    let mut lit = ChartStyle::default();
    lit.apply_theme(&light);
    let mut unlit = ChartStyle::default();
    unlit.apply_theme(&dark);
    assert_eq!(lit.candles.forming_opacity, unlit.candles.forming_opacity);
    let alpha = |opacity: f32| (opacity * lit.candles.forming_opacity * 255.0).round() as u8;
    for (up, rgb) in [(true, [76, 175, 80]), (false, [0, 0, 0])] {
        let forming = lit.candles.resolved(up, true);
        let [r, g, b, a] = forming.fill.unwrap();
        assert_eq!([r, g, b], rgb, "the side colour, not a grey");
        assert_eq!(a, alpha(lit.candles.fill_opacity));
        assert_eq!(forming.outline[..3], [0, 0, 0]);
        assert_eq!(forming.outline[3], alpha(lit.candles.outline_opacity));
        let dark_fill = unlit.candles.resolved(up, true).fill.unwrap();
        assert_eq!(dark_fill[3], alpha(unlit.candles.fill_opacity));
    }
}
#[test]
fn width_only_edit_preserves_inheritance_and_equal_default_explicit_survives_switch() {
    let mut style = ChartStyle::default();
    let original = style.candles.bull_fill;
    style.candles.wick_width = 3.0;
    style.ownership.bull_fill = Inheritance::Explicit;
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    assert!(style.apply_theme(&light));
    assert_eq!(style.candles.bull_fill, original);
    assert_eq!(style.candles.wick_width, 3.0);
    assert_ne!(style.canvas, ChartStyle::default().canvas);
    assert_ne!(
        style.candles.bear_fill,
        ChartStyle::default().candles.bear_fill
    );
    assert!(!style.apply_theme(&light));
}
#[test]
fn fresh_charts_take_the_theme_time_grid_and_contour_until_the_trader_sets_them() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let dark = ResolvedTheme::default();
    let mut fresh = ChartStyle::default();
    fresh.apply_theme(&light);
    assert!(fresh.canvas.time_grid_enabled);
    assert_eq!(fresh.candles.outline_width, 1.0);
    // Pure black, one pixel: TradingView's contour and wick.
    assert_eq!(fresh.candles.resolved(true, false).outline, [0, 0, 0, 255]);
    assert_eq!(
        fresh.candles.resolved(false, false).wick,
        Some([0, 0, 0, 255])
    );
    fresh.apply_theme(&dark);
    assert!(!fresh.canvas.time_grid_enabled);
    assert_eq!(fresh.candles.outline_width, 1.25);
    assert_eq!(
        fresh,
        ChartStyle::default(),
        "Dark resolves to the code default"
    );
    // The slate plot keeps Dark's contour; the time grid is Light's.
    fresh.apply_theme(light.bookmap());
    assert!(fresh.canvas.time_grid_enabled);
    assert_eq!(fresh.candles.outline_width, 1.25);
    // Switched by hand, the answer survives every theme.
    let mut chosen = ChartStyle::default();
    chosen.canvas.time_grid_enabled = false;
    chosen.ownership.time_grid = Inheritance::Explicit;
    chosen.candles.outline_width = 2.0;
    chosen.ownership.outline_width = Inheritance::Explicit;
    chosen.candles.wick_opacity = 0.5;
    chosen.ownership.wick_opacity = Inheritance::Explicit;
    for theme in [&light, &dark] {
        chosen.apply_theme(theme);
        assert!(!chosen.canvas.time_grid_enabled);
        assert_eq!(chosen.candles.outline_width, 2.0);
        assert_eq!(chosen.candles.wick_opacity, 0.5);
    }
    // A preset owns the contour, never the canvas's time grid.
    let mut preset = ChartStyle::default();
    preset.apply_preset(CandlePreset::Classic);
    assert_eq!(preset.ownership.outline_width, Inheritance::Explicit);
    assert_eq!(preset.ownership.time_grid, Inheritance::Theme);
}
#[test]
fn dark_is_exact_and_presets_capture_intended_fields() {
    let mut style = ChartStyle::default();
    assert!(!style.apply_theme(&ResolvedTheme::default()));
    style.apply_preset(CandlePreset::Classic);
    assert_eq!(style.ownership.bull_fill, Inheritance::Explicit);
    assert_eq!(style.ownership.background, Inheritance::Theme);
    let mut saved = style.snapshot();
    assert!(!saved.apply_theme(&ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap()));
}
