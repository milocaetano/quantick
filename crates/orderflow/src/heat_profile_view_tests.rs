//! A heat profile as the view paints it: the ramp each profile lays over a palette.

use crate::HeatmapConfig;
use crate::config::HeatmapTheme;
use crate::config::theme::{self, OrderflowRenderStyle, PaletteChoice};
use crate::heat_profile::{BLUISH_HEAT_PROFILE, COLOURFUL_HEAT_PROFILE, HeatProfile};
use quantick_appearance::ResolvedTheme;
use quantick_orderbook::BookSide;

fn style(profile: HeatProfile, palette: PaletteChoice) -> OrderflowRenderStyle {
    let config = HeatmapConfig {
        heat_profile: profile,
        palette,
        ..HeatmapConfig::default()
    };
    OrderflowRenderStyle::with_appearance(
        &config,
        [0, 0, 0, 255],
        &ResolvedTheme::bundled_dark().orderflow,
    )
}

/// The colourful profile paints the palette's own ramp, whichever the asset's
/// palette is: its colours are exactly what they were before profiles.
#[test]
fn the_colourful_profile_paints_the_palettes_own_ramp() {
    let bundled = ResolvedTheme::bundled_dark().orderflow;
    for intensity in [0.0, 0.3, 0.6, 0.95, 1.0] {
        let inherited = style(COLOURFUL_HEAT_PROFILE, PaletteChoice::Inherited);
        let mut before = OrderflowRenderStyle {
            heat_profile: COLOURFUL_HEAT_PROFILE,
            ..Default::default()
        };
        before.resolve_palette(PaletteChoice::Inherited, &bundled);
        assert_eq!(
            inherited.thermal_rgb(intensity),
            before.thermal_rgb(intensity)
        );
        let bookmap = style(COLOURFUL_HEAT_PROFILE, PaletteChoice::legacy());
        assert_eq!(
            bookmap.thermal_rgb(intensity),
            theme::thermal_rgb(HeatmapTheme::Bookmap, intensity)
        );
        assert_eq!(
            bookmap.resting_rgb(BookSide::Ask, intensity),
            theme::resting_rgb(HeatmapTheme::Bookmap, BookSide::Ask, intensity)
        );
    }
}

/// The bluish profile paints its own navy-to-cream ramp over any palette the
/// asset saved, a historical one included: the ground navy, the top cream.
#[test]
fn the_bluish_profile_paints_its_own_ramp_over_any_palette() {
    for palette in [PaletteChoice::Inherited, PaletteChoice::legacy()] {
        let calm = style(BLUISH_HEAT_PROFILE, palette);
        assert_eq!(calm.thermal_rgb(0.0), [0x15, 0x11, 0x42], "{palette:?}");
        assert_eq!(calm.thermal_rgb(1.0), [0xff, 0xf4, 0xdb], "{palette:?}");
        assert_eq!(calm.thermal_rgb(0.93), [0xca, 0xe1, 0x99], "{palette:?}");
        assert_eq!(
            calm.resting_rgb(BookSide::Bid, 1.0),
            [0xff, 0xf4, 0xdb],
            "{palette:?}"
        );
    }
}
