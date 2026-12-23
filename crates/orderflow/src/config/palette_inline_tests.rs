use super::*;

/// A style whose heat reads the palette's own ramp.
fn on_the_palettes_ramp() -> OrderflowRenderStyle {
    OrderflowRenderStyle {
        heat_profile: crate::heat_profile::COLOURFUL_HEAT_PROFILE,
        ..Default::default()
    }
}

#[test]
fn configured_dark_preserves_every_historical_palette_byte_and_ramp_sample() {
    let inherited = &quantick_appearance::ResolvedTheme::bundled_dark().orderflow;
    let mut style = on_the_palettes_ramp();
    style.resolve_palette(PaletteChoice::Inherited, inherited);
    let p = style.colors(|c| c);
    let old = Palette::for_theme(HeatmapTheme::Bookmap, |c| c);
    assert_eq!(format!("{p:?}"), format!("{old:?}"));
    for i in 0..=1000 {
        let intensity = i as f32 / 1000.0;
        assert_eq!(
            style.thermal_rgb(intensity),
            super::super::theme::thermal_rgb(HeatmapTheme::Bookmap, intensity)
        );
        for side in [BookSide::Bid, BookSide::Ask] {
            assert_eq!(
                style.resting_rgb(side, intensity),
                super::super::theme::resting_rgb(HeatmapTheme::Bookmap, side, intensity)
            );
        }
    }
}
#[test]
fn authored_palette_changes_fresh_defaults_while_historical_choices_keep_exact_output() {
    let authored = quantick_appearance::ResolvedTheme::parse(
        "version=1\nname='Authored palette'\n[orderflow]\nramp=['#000000','#111111','#222222','#333333','#444444','#555555','#666666','#777777','#888888']\n[orderflow.colors]\nbuy='#007752'\nseparator='#223344AA'",
    ).unwrap();
    let mut style = on_the_palettes_ramp();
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
