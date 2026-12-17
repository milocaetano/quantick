use crate::{DARK, LIGHT, ResolvedTheme};

#[test]
fn dark_derives_its_axes_and_light_fixes_them() {
    let dark = ResolvedTheme::parse(DARK).unwrap();
    assert_eq!(dark.chart_axes, super::ChartAxes::default());
    assert_eq!(dark.candle_outline_width, 1.25);
    assert!(!dark.chart_time_grid);
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    assert_eq!(light.chart_axes.price_gutter, Some(72.0));
    // The gutter holds a `999999.99` label at light's size and its chip.
    let label = 9.0 * 0.6 * light.chart_axes.price_label_size.unwrap() + 9.0;
    assert!(light.chart_axes.price_gutter.unwrap() >= label);
    assert_eq!(light.chart_axes.time_strip, Some(30.0));
    assert_eq!(light.candle_outline_width, 1.0);
    assert_eq!(
        (light.candle_outline_opacity, light.candle_wick_opacity),
        (1.0, 1.0)
    );
    assert_eq!(
        (dark.candle_outline_opacity, dark.candle_wick_opacity),
        (0.96, 0.90)
    );
    assert!(light.chart_time_grid);
    // The slate plot keeps Dark's contour, and the time grid follows Light.
    assert_eq!(light.bookmap().candle_outline_width, 1.25);
    assert_eq!(light.bookmap().candle_outline_opacity, 0.96);
    assert_eq!(light.bookmap().candle_wick_opacity, 0.90);
    assert!(light.bookmap().chart_time_grid);
}

#[test]
fn an_older_document_inherits_and_out_of_range_values_are_refused() {
    let older = ResolvedTheme::parse("version=1\nname='Older'\ndark=false\n").unwrap();
    assert_eq!(older.candle_outline_width, 1.25);
    assert!(!older.chart_time_grid);
    assert_eq!(older.chart_axes, super::ChartAxes::default());
    let half =
        ResolvedTheme::parse("version=1\nname='Half'\n[chart_axes]\ntime_strip=30.0\n").unwrap();
    assert_eq!(half.chart_axes.time_strip, Some(30.0));
    assert_eq!(half.chart_axes.price_gutter, None);
    for (source, field) in [
        ("candle_outline_width=nan", "candle_outline_width"),
        ("candle_outline_width=0.4", "candle_outline_width"),
        ("candle_outline_width=4.5", "candle_outline_width"),
        ("candle_outline_opacity=1.5", "candle_outline_opacity"),
        ("candle_wick_opacity=nan", "candle_wick_opacity"),
        ("[chart_axes]\nprice_gutter=8.0", "chart_axes.price_gutter"),
        ("[chart_axes]\ntime_strip=inf", "chart_axes.time_strip"),
        (
            "[chart_axes]\nprice_label_size=5.0",
            "chart_axes.price_label_size",
        ),
        (
            "[chart_axes]\nprice_line_spacing=4.0",
            "chart_axes.price_line_spacing",
        ),
    ] {
        let error = ResolvedTheme::parse(&format!("version=1\nname='Bad'\n{source}")).unwrap_err();
        assert_eq!(error.field, field, "{source}");
    }
    assert!(ResolvedTheme::parse("version=1\nname='Bad'\n[chart_axes]\nwidth=8.0").is_err());
}
