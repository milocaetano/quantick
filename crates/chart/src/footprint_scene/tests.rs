//! The footprint layer's contrast budget, graded against the default theme.
use super::bar::{CLUSTER_TOTAL_SILHOUETTE_ALPHA, IMBALANCE_CELL_ALPHA};
use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::contrast::{contrast_ratio, over, side_ink};
use quantick_appearance::{PremultipliedRgba, ResolvedTheme, Token};
use quantick_engine::Side;

/// The floor WCAG calls readable for body text. Every number this layer
/// draws is measured against it — no exemptions, because a number a trader
/// cannot read is a number that is not there.
const AA: f32 = 4.5;

fn side_color(theme: &ResolvedTheme, side: Side) -> PremultipliedRgba {
    theme.color(match side {
        Side::Buy => Token::Buy,
        Side::Sell => Token::Sell,
    })
}

/// The plate is what makes the ladder's contrast a constant. Proven
/// against every background the layer can actually sit on: the canvas, a
/// candle body at each of the four appearance presets, and the depth map's
/// brightest bands.
///
/// Two of those presets used to fail — `Glass` at 4.07:1 and `Classic` at
/// 2.18:1 — because the ladder had no plate and inherited whatever the
/// trader's taste in candles left behind. That is the defect this test
/// exists to keep out.
#[test]
fn the_ladder_plate_makes_every_background_readable() {
    let theme = ResolvedTheme::default();
    let canvas = theme.color(Token::Canvas);
    let candle_at =
        |fill: f32, side: Side| over(side_color(&theme, side).gamma_multiply(fill), canvas);
    let backgrounds = [
        ("canvas", canvas),
        ("orderflow buy", candle_at(0.20, Side::Buy)),
        ("orderflow sell", candle_at(0.20, Side::Sell)),
        ("glass buy", candle_at(0.35, Side::Buy)),
        ("glass sell", candle_at(0.35, Side::Sell)),
        ("classic buy", candle_at(1.0, Side::Buy)),
        ("classic sell", candle_at(1.0, Side::Sell)),
        ("heat cyan", PremultipliedRgba::from_rgb(0x00, 0xC2, 0xC4)),
        ("heat amber", PremultipliedRgba::from_rgb(0xFA, 0x9E, 0x2C)),
        ("heat peak", PremultipliedRgba::from_rgb(0xFF, 0xFA, 0xE8)),
    ];
    let ink = |side| side_ink(side_color(&theme, side));
    for (name, background) in backgrounds {
        let plate = over(theme.color(Token::Casing), background);
        for (ink_name, ink) in [
            ("ordinary", theme.color(Token::TextPrimary)),
            ("buy", ink(Side::Buy)),
            ("sell", ink(Side::Sell)),
        ] {
            let ratio = contrast_ratio(ink, plate);
            assert!(
                ratio >= AA,
                "{ink_name} ink over the plate on {name}: {ratio:.2}:1"
            );
        }
        // And on an imbalanced row, where the cell sinks below the plate.
        for side in [Side::Buy, Side::Sell] {
            let cell = over(
                side_color(&theme, side).gamma_multiply(IMBALANCE_CELL_ALPHA),
                plate,
            );
            let ratio = contrast_ratio(ink(side), cell);
            assert!(
                ratio >= AA,
                "{side:?} ink over its imbalanced cell on {name}: {ratio:.2}:1"
            );
        }
    }
}

/// The cluster's total column carries a silhouette instead of a heat step,
/// and that is what buys it one ink with no flip rule. The ceiling is
/// load-bearing: past it the column re-enters the unreadable band.
#[test]
fn the_total_columns_silhouette_stays_under_its_ceiling() {
    let theme = ResolvedTheme::default();
    let plate = over(theme.color(Token::Casing), theme.color(Token::Canvas));
    let profile = PremultipliedRgba::from_rgb(0xD8, 0xD8, 0xD8);
    let filled = over(
        profile.gamma_multiply(CLUSTER_TOTAL_SILHOUETTE_ALPHA),
        plate,
    );
    let ratio = contrast_ratio(theme.color(Token::TextPrimary), filled);
    assert!(
        ratio >= AA,
        "primary ink over the total column's silhouette: {ratio:.2}:1"
    );
    const {
        assert!(
            CLUSTER_TOTAL_SILHOUETTE_ALPHA <= 0.42,
            "past 0.42 the silhouette needs a flip rule of its own"
        );
    }
}
