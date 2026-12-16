use super::*;
use quantick_appearance::orderflow::LEGACY_RAMP_STOPS;
#[test]
fn configured_dark_preserves_every_historical_palette_byte_and_reads_its_own_ramp() {
    let inherited = &quantick_appearance::ResolvedTheme::bundled_dark().orderflow;
    let mut style = OrderflowRenderStyle::default();
    style.resolve_palette(PaletteChoice::Inherited, inherited);
    let p = style.colors(|c| c);
    let old = Palette::for_theme(HeatmapTheme::Bookmap, |c| c);
    assert_eq!(format!("{p:?}"), format!("{old:?}"));
    // The heat ramp is the theme's own (the trader's navy-to-cream), read at
    // the historical stops; the historical Bookmap choice keeps its knots.
    for (knot, stop) in inherited.ramp.iter().zip(LEGACY_RAMP_STOPS) {
        assert_eq!(style.thermal_rgb(f32::from(stop) / 1000.0), *knot, "{stop}");
    }
    assert_eq!(style.thermal_rgb(0.0), [21, 17, 66]);
    assert_eq!(style.thermal_rgb(1.0), [255, 244, 219]);
}
#[test]
fn authored_palette_changes_fresh_defaults_while_historical_choices_keep_exact_output() {
    let authored = quantick_appearance::ResolvedTheme::parse(
        "version=1\nname='Authored palette'\n[orderflow]\nramp=['#000000','#111111','#222222','#333333','#444444','#555555','#666666','#777777','#888888']\n[orderflow.colors]\nbuy='#007752'\nseparator='#223344AA'",
    ).unwrap();
    let mut style = OrderflowRenderStyle::default();
    style.resolve_palette(PaletteChoice::Inherited, &authored.orderflow);
    assert_ne!(
        style.thermal_rgb(0.5),
        super::super::theme::thermal_rgb(HeatmapTheme::Bookmap, 0.5)
    );
    assert_eq!(style.colors(|c| c).buy, authored.orderflow.buy);
    for theme in [
        HeatmapTheme::Bookmap,
        HeatmapTheme::HighContrast,
        HeatmapTheme::ColorBlind,
    ] {
        style.resolve_palette(PaletteChoice::Historical(theme), &authored.orderflow);
        for i in 0..=100 {
            assert_eq!(
                style.thermal_rgb(i as f32 / 100.0),
                super::super::theme::thermal_rgb(theme, i as f32 / 100.0)
            );
        }
    }
}
