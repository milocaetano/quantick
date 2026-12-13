use super::*;
use crate::{
    ResolvedTheme,
    contrast::{contrast_ratio, relative_luminance},
};

/// Text contrast for normal-size words (WCAG AA).
const TEXT: f32 = 4.5;
/// Contrast for a non-text mark: a border, a rule, a stripe.
const MARK: f32 = 3.0;

fn both() -> [&'static ResolvedTheme; 2] {
    [ResolvedTheme::bundled(false), ResolvedTheme::bundled(true)]
}

#[test]
fn every_panel_word_reads_on_its_surface_in_both_themes() {
    for theme in both() {
        for surface in WORDED {
            let ratio = contrast_ratio(theme.color(surface.ink), theme.color(surface.fill));
            assert!(
                ratio >= TEXT,
                "{} {:?} on {:?}: {ratio:.2}",
                theme.name,
                surface.ink,
                surface.fill
            );
        }
    }
}

#[test]
fn light_blocks_stand_apart_from_the_ground_and_the_band_from_its_block() {
    let light = ResolvedTheme::bundled(false);
    let edge = light.color(BLOCK_EDGE);
    assert!(contrast_ratio(edge, light.color(Token::PanelBlock)) >= 2.0);
    assert!(
        contrast_ratio(
            light.color(Token::PanelBand),
            light.color(Token::PanelBlock)
        ) >= MARK
    );
    assert!(
        contrast_ratio(
            light.color(Token::PanelPlate),
            light.color(Token::PanelGround)
        ) >= MARK
    );
}

#[test]
fn light_wears_the_picked_graphite_hexes() {
    let light = ResolvedTheme::bundled(false);
    for (token, rgb) in [
        (Token::PanelGround, [0xDF, 0xE2, 0xE6]),
        (Token::PanelPlate, [0x2B, 0x30, 0x37]),
        (Token::PanelPlateInk, [0xF2, 0xF4, 0xF7]),
        (Token::PanelBlock, [0xFF, 0xFF, 0xFF]),
        (Token::PanelBlockEdge, [0x9A, 0xA1, 0xAB]),
        (Token::PanelBand, [0x4A, 0x50, 0x59]),
        (Token::PanelBandState, [0xD5, 0xDA, 0xE1]),
        (Token::PanelCaption, [0x4A, 0x50, 0x59]),
        (Token::PanelCaptionRule, [0xC9, 0xCE, 0xD6]),
        (Token::PanelFooter, [0xC9, 0xCE, 0xD6]),
        (Token::PanelStrongInk, [0x2B, 0x30, 0x37]),
        (Token::PanelFilterBar, [0xCD, 0xD2, 0xD9]),
        (Token::PanelLiveRow, [0xE9, 0xEC, 0xEF]),
        (Token::PanelStripeLoss, [0xB3, 0x26, 0x1E]),
    ] {
        let [r, g, b, _] = light.color(token).to_array();
        assert_eq!([r, g, b], rgb, "{token:?}");
    }
}

/// Dark gains the structure only: each panel colour is the Dark colour
/// the panels painted there before, named.
#[test]
fn dark_panel_colours_mirror_the_dark_tokens_they_replace() {
    let dark = ResolvedTheme::bundled(true);
    let mirrors = [
        (Token::PanelGround, Token::Chrome),
        (Token::PanelPlate, Token::Inset),
        (Token::PanelPlateInk, Token::TextPrimary),
        (Token::PanelBlock, Token::LedgerCard),
        (Token::PanelBlockEdge, Token::LedgerCardEdge),
        (Token::PanelBand, Token::LedgerCardEdge),
        (Token::PanelBandState, Token::TextMuted),
        (Token::PanelCaption, Token::TextMuted),
        (Token::PanelCaptionRule, Token::LedgerCardEdge),
        (Token::PanelFooter, Token::Inset),
        (Token::PanelStrongInk, Token::TextPrimary),
        (Token::PanelFilterBar, Token::Inset),
        (Token::PanelLiveRow, Token::LedgerSession),
        (Token::PanelStripeLoss, Token::LossInk),
        (Token::PanelGainInk, Token::BuyInk),
    ];
    for (panel, mirrored) in mirrors {
        assert_eq!(dark.color(panel), dark.color(mirrored), "{panel:?}");
    }
    let panels = Token::ALL.iter().filter(|t| t.key().starts_with("panel_"));
    assert_eq!(
        panels.count(),
        mirrors.len(),
        "every panel token is mirrored"
    );
}

/// A band under the pointer still reads: its title and its state words
/// on the hover fill. Light's hover steps darker than the band; Dark's
/// steps lighter, never down to a hole under the band.
#[test]
fn a_hovered_band_reads_and_steps_the_right_way_off_the_band() {
    for theme in both() {
        let hover = band_hover(theme.dark);
        for ink in [BAND.ink, hover.ink] {
            let ratio = contrast_ratio(theme.color(ink), theme.color(hover.fill));
            assert!(ratio >= TEXT, "{} {ink:?}: {ratio:.2}", theme.name);
        }
        let luminance = |token| relative_luminance(theme.color(token));
        let lighter = luminance(hover.fill) > luminance(BAND.fill);
        assert_eq!(lighter, theme.dark, "{}", theme.name);
    }
    let dark = ResolvedTheme::bundled(true);
    let luminance = |token| relative_luminance(dark.color(token));
    assert!(luminance(band_hover(true).fill) > luminance(BLOCK.fill));
}

#[test]
fn a_trade_stripe_reads_against_its_white_card() {
    for theme in both() {
        for sign in [Ordering::Greater, Ordering::Less] {
            let stripe = theme.color(result_stripe(sign));
            let ratio = contrast_ratio(stripe, theme.color(Token::PanelBlock));
            assert!(ratio >= MARK, "{} {sign:?}: {ratio:.2}", theme.name);
        }
    }
}

#[test]
fn captions_are_capitals() {
    assert_eq!(caption_words("size & placement"), "SIZE & PLACEMENT");
}
