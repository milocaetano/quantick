//! The folded chart's handle in both bundled themes, and stored themes
//! written before its tokens existed or while the older rail's still did.
use crate::surface_dump_tests::before_lights;
use crate::{DARK, LIGHT, PremultipliedRgba, ResolvedTheme, ThemeDocument, Token};

const TOKENS: [Token; 5] = [
    Token::FoldHandle,
    Token::FoldHandleHover,
    Token::FoldHandleEdge,
    Token::FoldCount,
    Token::FoldCountInk,
];

fn rgb(hex: u32) -> PremultipliedRgba {
    let [_, r, g, b] = hex.to_be_bytes();
    PremultipliedRgba::from_rgb(r, g, b)
}

/// The trader's pick (option 2 of the mock): the handle at rest, under the
/// pointer, and its outline; and the quieter pill that writes a count.
#[test]
fn both_bundled_themes_paint_the_handle_as_the_mock_draws_it() {
    let dark = [0x9AA5B8, 0x5AA9FF, 0x10141D, 0x566074, 0xE1E6F0];
    let light = [0x6B737E, 0x2F7FD6, 0xFFFFFF, 0x6B737E, 0xFFFFFF];
    for (source, hexes) in [(DARK, dark), (LIGHT, light)] {
        let theme = ResolvedTheme::parse(source).unwrap();
        for (token, hex) in TOKENS.into_iter().zip(hexes) {
            let key = token.key();
            assert_eq!(theme.color(token), rgb(hex), "{}: {key}", theme.name);
        }
    }
}

/// A theme saved with the older rail's colours still loads, those left out.
#[test]
fn a_stored_theme_with_the_old_rail_colours_still_loads() {
    for source in [DARK, LIGHT] {
        let old = [
            "rail_band",
            "rail_edge",
            "rail_grip",
            "rail_band_hover",
            "rail_edge_hover",
            "rail_grip_hover",
        ];
        let lines: String = old.map(|key| format!("{key} = \"#38425C\"\n")).concat();
        let stored = source.replacen("[colors]\n", &format!("[colors]\n{lines}"), 1);
        assert_ne!(stored, source);
        let theme = ThemeDocument::parse(&stored).unwrap().resolve().unwrap();
        let bundled = ResolvedTheme::parse(source).unwrap();
        for token in TOKENS {
            assert_eq!(theme.color(token), bundled.color(token), "{}", token.key());
        }
    }
}

/// A stored theme is a frozen copy of the bundled file it was picked from:
/// one saved before the lights, lacking every token the frozen dump does not
/// name, has no handle token and still paints the handle in its own mode's bundled
/// colours, never Dark's on a Light copy.
#[test]
fn a_frozen_copy_from_before_the_lights_takes_its_own_modes_handle() {
    let before = before_lights();
    for source in [DARK, LIGHT] {
        let frozen: String = source
            .lines()
            .filter(|line| {
                let key = line.split('=').next().unwrap_or_default().trim();
                Token::from_key(key).is_none_or(|token| before.contains(&token))
            })
            .map(|line| format!("{line}\n"))
            .collect();
        let document = ThemeDocument::parse(&frozen).unwrap();
        for token in TOKENS {
            assert!(
                !document.colors.contains_key(token.key()),
                "{}",
                token.key()
            );
        }
        let bundled = ResolvedTheme::parse(source).unwrap();
        let theme = document.resolve().unwrap();
        for token in TOKENS {
            let key = token.key();
            assert_eq!(
                theme.color(token),
                bundled.color(token),
                "{}: {key}",
                bundled.name
            );
        }
    }
}
