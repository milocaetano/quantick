use super::*;
use crate::style::CandlePreset;

/// Light's contours are all black; its chip keeps the green and black it
/// wore before. Dark's chip stays the candle's outline, custom or not.
#[test]
fn the_last_price_chip_keeps_a_colour_per_direction() {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let candles = CandlePreset::OrderFlow.style();
    assert_eq!(last_price_rgb(&light, &candles, true), [0x3D, 0x85, 0x40]);
    assert_eq!(last_price_rgb(&light, &candles, false), [0, 0, 0]);
    // The slate plot's chip keeps its outline colours too.
    assert_eq!(
        last_price_rgb(light.bookmap(), &candles, true),
        [0x68, 0xE0, 0xC9]
    );
    assert_eq!(
        last_price_rgb(light.bookmap(), &candles, false),
        [0xFF, 0x89, 0x8B]
    );
    let dark = ResolvedTheme::default();
    let mut custom = candles;
    custom.bull_outline = [1, 2, 3];
    assert_eq!(last_price_rgb(&dark, &custom, true), [1, 2, 3]);
    assert_eq!(last_price_rgb(&dark, &custom, false), candles.bear_outline);
}
