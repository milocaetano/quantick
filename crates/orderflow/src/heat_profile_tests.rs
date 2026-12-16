use super::*;
use crate::HeatmapConfig;
use crate::config::HeatmapTheme;
use crate::config::theme::{self, OrderflowRenderStyle, PaletteChoice};
use quantick_appearance::ResolvedTheme;
use quantick_orderbook::BookSide;

/// Each built-in profile is found by its name, and nothing else is.
#[test]
fn a_built_in_profile_is_found_by_its_name() {
    for (name, profile) in BUILT_IN_HEAT_PROFILES {
        assert_eq!(HeatProfile::built_in(name), Some(profile));
    }
    assert_eq!(
        HeatProfile::built_in("default"),
        Some(HeatProfile::default())
    );
    assert_eq!(HeatProfile::built_in("Calm"), None);
    assert_eq!(HeatProfile::built_in(""), None);
}

/// Cuts are shares strictly between 0 and 1, each above the one before.
#[test]
fn band_cuts_must_rise_inside_the_book() {
    let calm: [f64; 15] = std::array::from_fn(|index| CALM_HEAT_PROFILE.band_ranks.share(index));
    assert_eq!(BandRanks::new(calm), Ok(CALM_HEAT_PROFILE.band_ranks));
    let mut flat = calm;
    flat[4] = flat[3];
    assert_eq!(
        BandRanks::new(flat),
        Err(BandRanksError::NotRising { band: 5 })
    );
    let mut whole = calm;
    whole[14] = 1.0;
    assert_eq!(
        BandRanks::new(whole),
        Err(BandRanksError::OutOfRange {
            band: 15,
            share: 1.0
        })
    );
}

/// Every profile's cuts rise, each a share of the book.
#[test]
fn every_profile_cuts_the_book_in_rising_shares() {
    for (name, profile) in BUILT_IN_HEAT_PROFILES {
        let shares: Vec<f64> = profile.band_ranks.shares().collect();
        assert!(shares.windows(2).all(|pair| pair[0] < pair[1]), "{name}");
        assert!(shares.iter().all(|share| (0.0..1.0).contains(share)));
    }
}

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

/// The default profile paints the palette's own ramp, whichever the asset's
/// palette is: its colours are exactly what they were before profiles.
#[test]
fn the_default_profile_paints_the_palettes_own_ramp() {
    let bundled = ResolvedTheme::bundled_dark().orderflow;
    for intensity in [0.0, 0.3, 0.6, 0.95, 1.0] {
        let inherited = style(HeatProfile::default(), PaletteChoice::Inherited);
        let mut before = OrderflowRenderStyle::default();
        before.resolve_palette(PaletteChoice::Inherited, &bundled);
        assert_eq!(
            inherited.thermal_rgb(intensity),
            before.thermal_rgb(intensity)
        );
        let bookmap = style(HeatProfile::default(), PaletteChoice::legacy());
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

/// The calm profile paints its own navy-to-cream ramp over any palette the
/// asset saved, a historical one included: the ground navy, the top cream.
#[test]
fn the_calm_profile_paints_its_own_ramp_over_any_palette() {
    for palette in [PaletteChoice::Inherited, PaletteChoice::legacy()] {
        let calm = style(CALM_HEAT_PROFILE, palette);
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
