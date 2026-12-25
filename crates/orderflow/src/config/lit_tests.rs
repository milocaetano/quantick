use super::*;
use quantick_appearance::{ChartSurface, LIGHT, ResolvedTheme};

/// A profile without a ramp for white, as the config defines one.
fn unlit(mut style: OrderflowRenderStyle) -> OrderflowRenderStyle {
    style.heat_profile.lit_ramp = None;
    style
}

/// The lit flow pane's palette outranks any the pane picked for the island,
/// reads its ramp on its own stops under a profile with none for white, and
/// rims its bubbles; the island keeps the trader's pick.
#[test]
fn the_lit_palette_outranks_a_picked_one_and_reads_its_own_stops() {
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let lit = light.surface(ChartSurface::LitFlow).orderflow;
    let island = light.bookmap().orderflow;
    let picks = [
        PaletteChoice::Inherited,
        PaletteChoice::Snapshot(island),
        PaletteChoice::Historical(HeatmapTheme::HighContrast),
    ];
    for choice in picks {
        let mut style = OrderflowRenderStyle::default();
        style.resolve_palette(choice, &lit);
        assert_eq!(style.palette, Some(lit), "{choice:?}");
        assert_eq!(choice.resolve(&lit), lit);
        assert_eq!(choice.under(&island), choice);
    }
    let mut style = unlit(OrderflowRenderStyle::default());
    style.resolve_palette(PaletteChoice::Inherited, &lit);
    assert_eq!(style.thermal_rgb(0.0), [255, 255, 255]);
    assert_eq!(style.thermal_rgb(0.15), [0xF1, 0xF2, 0xF4]);
    assert_eq!(style.thermal_rgb(0.90), [0x8A, 0x2C, 0x7C]);
    assert_eq!(style.thermal_rgb(1.0), [0x3A, 0x0A, 0x33]);
    let rims = Some([[0x0A, 0x63, 0x44, 255], [0x8F, 0x1B, 0x27, 255]]);
    assert_eq!(style.colors(|c| c).flat_rims, rims);
    style.resolve_palette(PaletteChoice::Inherited, &island);
    assert_eq!(style.colors(|c| c).flat_rims, None);
}

/// On the lit pane weak liquidity reads further up the ramp and every cell
/// from the fade point up paints its grey opaque, so the book does not
/// wash out to the white ground. Paper, the island and Dark read the
/// intensity unchanged, resting size still painting the presence band.
#[test]
fn the_lit_palette_lifts_weak_liquidity_and_paints_it_opaque() {
    use super::super::theme::heat_fill_parts;
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let mut lit = unlit(OrderflowRenderStyle::default());
    let lit_palette = light.surface(ChartSurface::LitFlow).orderflow;
    lit.resolve_palette(PaletteChoice::Inherited, &lit_palette);
    assert!(
        lit.heat_position(0.05) >= 0.12,
        "{}",
        lit.heat_position(0.05)
    );
    assert_eq!(lit.heat_position(0.5), 0.5_f32.powf(0.7));
    // A half-strength cell at the look's full opacity lays its ramp grey
    // down whole, not half of it over white.
    let (rgb, alpha) = heat_fill_parts(&lit, BookSide::Bid, 0.5, 0.5).unwrap();
    assert_eq!(alpha, 1.0);
    let band = super::super::theme::quantize_heat(0.5_f32.powf(0.7));
    assert_eq!(rgb, lit.resting_rgb(BookSide::Bid, band));
    // The band and the side's faint tint are all that part it from the ramp.
    let ramp = lit.thermal_rgb(0.5_f32.powf(0.7));
    for (got, want) in rgb.into_iter().zip(ramp) {
        assert!(got.abs_diff(want) <= 6, "{rgb:?} against {ramp:?}");
    }
    assert!(rgb.into_iter().max().unwrap() < 200, "{rgb:?}");
    // Below the fade point a cell fades in; a carried one keeps its dimming.
    let (_, faint) = heat_fill_parts(&lit, BookSide::Ask, 0.05, 0.05).unwrap();
    assert!((faint - 0.5).abs() < 1e-5, "{faint}");
    let (_, carried) = heat_fill_parts(&lit, BookSide::Ask, 0.5, 0.25).unwrap();
    assert!((carried - 0.5).abs() < 1e-5, "{carried}");

    let dark = ResolvedTheme::parse(quantick_appearance::DARK).unwrap();
    for plain in [&light, light.bookmap(), &dark, dark.bookmap()] {
        let mut style = OrderflowRenderStyle::default();
        style.resolve_palette(PaletteChoice::Inherited, &plain.orderflow);
        for i in 0..=1000 {
            let v = i as f32 / 1000.0;
            assert_eq!(style.heat_position(v).to_bits(), v.to_bits());
            assert_eq!(style.heat_coverage(v), None);
        }
        // Resting size is never quantized away: it paints the presence
        // band at the presence floor of the look's opacity.
        let (rgb, alpha) = heat_fill_parts(&style, BookSide::Bid, 0.05, 0.05).unwrap();
        assert_eq!(
            rgb,
            style.resting_rgb(BookSide::Bid, super::super::theme::PRESENCE_INTENSITY)
        );
        assert_eq!(alpha, super::super::theme::PRESENCE_ALPHA);
    }
}
