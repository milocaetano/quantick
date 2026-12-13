use super::*;
#[test]
fn opacity_ownership_roundtrips_and_absent_field_preserves_legacy_numeric_value() {
    let light = quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    for ownership in [Inheritance::Theme, Inheritance::Explicit] {
        let mut style = ChartStyle::default();
        style.candles.wick_width = 3.0;
        style.candles.fill_opacity = 0.20;
        style.ownership.fill_opacity = ownership;
        let text = toml::to_string(&StyleFile::from(&style)).unwrap();
        let mut loaded: ChartStyle = toml::from_str::<StyleFile>(&text).unwrap().into();
        assert_eq!(loaded, style);
        loaded.apply_theme(&light);
        assert_eq!(
            loaded.candles.fill_opacity,
            if ownership == Inheritance::Theme {
                1.0
            } else {
                0.20
            }
        );
        assert_eq!(loaded.candles.wick_width, 3.0);
        let mut legacy: toml::Value = toml::from_str(&text).unwrap();
        legacy["ownership"]
            .as_table_mut()
            .unwrap()
            .remove("fill_opacity");
        let mut loaded: ChartStyle = legacy.try_into::<StyleFile>().unwrap().into();
        loaded.apply_theme(&light);
        assert_eq!(loaded.candles.fill_opacity, 0.20);
        assert_eq!(loaded.ownership.fill_opacity, Inheritance::Explicit);
    }
}
#[test]
fn ownership_roundtrips_and_legacy_concrete_values_remain_explicit() {
    let mut style = ChartStyle::default();
    style.candles.outline_width = 3.0;
    // An edited width is the trader's, as the appearance window marks it.
    style.ownership.outline_width = Inheritance::Explicit;
    style.ownership.bull_fill = Inheritance::Explicit;
    let text = toml::to_string(&StyleFile::from(&style)).unwrap();
    let mut loaded: ChartStyle = toml::from_str::<StyleFile>(&text).unwrap().into();
    assert_eq!(loaded, style);
    loaded.apply_theme(
        &quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap(),
    );
    assert_eq!(loaded.candles.bull_fill, style.candles.bull_fill);
    assert_ne!(loaded.canvas, style.canvas);
    assert_eq!(loaded.candles.outline_width, 3.0);
    let mut legacy: toml::Value = toml::from_str(&text).unwrap();
    legacy.as_table_mut().unwrap().remove("ownership");
    let mut loaded: ChartStyle = legacy.try_into::<StyleFile>().unwrap().into();
    assert!(!loaded.apply_theme(
        &quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap()
    ));
}
/// A style saved before the grid split in two keeps its one grid as the
/// horizontal one and opens with no vertical grid, under any theme.
#[test]
fn a_style_saved_before_the_time_grid_keeps_its_grid_and_opens_without_one() {
    let light = quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    for grid_enabled in [true, false] {
        let mut style = ChartStyle::default();
        style.canvas.grid_enabled = grid_enabled;
        let mut legacy: toml::Value =
            toml::from_str(&toml::to_string(&StyleFile::from(&style)).unwrap()).unwrap();
        legacy["canvas"]
            .as_table_mut()
            .unwrap()
            .remove("time_grid_enabled");
        for marker in [
            "outline_width",
            "outline_opacity",
            "wick_opacity",
            "time_grid",
        ] {
            legacy["ownership"].as_table_mut().unwrap().remove(marker);
        }
        let file: StyleFile = legacy.try_into().unwrap();
        assert!(file.valid());
        let mut loaded: ChartStyle = file.into();
        loaded.apply_theme(&light);
        assert_eq!(loaded.canvas.grid_enabled, grid_enabled);
        assert!(!loaded.canvas.time_grid_enabled);
        assert_eq!(loaded.ownership.time_grid, Inheritance::Explicit);
        assert_eq!(loaded.ownership.outline_width, Inheritance::Explicit);
        assert_eq!(loaded.candles.outline_width, style.candles.outline_width);
        assert_eq!(loaded.ownership.wick_opacity, Inheritance::Explicit);
        assert_eq!(loaded.candles.wick_opacity, style.candles.wick_opacity);
        assert_eq!(
            loaded.candles.outline_opacity,
            style.candles.outline_opacity
        );
    }
}
#[test]
fn the_time_grid_and_its_owner_roundtrip() {
    let mut style = ChartStyle::default();
    style.canvas.time_grid_enabled = true;
    style.ownership.time_grid = Inheritance::Explicit;
    let text = toml::to_string(&StyleFile::from(&style)).unwrap();
    assert!(text.contains("time_grid_enabled = true"), "{text}");
    let loaded: ChartStyle = toml::from_str::<StyleFile>(&text).unwrap().into();
    assert_eq!(loaded, style);
}
