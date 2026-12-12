//! A workspace's look, pinned for every palette colour and a spread of
//! custom ones in both themes: the fixture was written from the helpers it
//! replaced, so every surface paints what it painted before.
use super::*;
use quantick_appearance::{LIGHT, ResolvedTheme};

fn themes() -> [ResolvedTheme; 2] {
    [
        ResolvedTheme::default(),
        ResolvedTheme::parse(LIGHT).unwrap(),
    ]
}

/// The presets, then each corner and edge midpoint of the RGB cube and the
/// customs the contrast tests walk.
fn colours() -> impl Iterator<Item = WorkspaceColour> {
    let steps = [0x00, 0x80, 0xFF];
    let cube = steps.into_iter().flat_map(move |r| {
        steps
            .into_iter()
            .flat_map(move |g| steps.map(|b| [r, g, b]))
    });
    let customs = [[0xEE; 3], [0x7A, 0xCA, 0x27], [0x10, 0x20, 0x40]];
    (0..16)
        .filter_map(WorkspaceColour::preset)
        .chain(cube.chain(customs).map(WorkspaceColour::Custom))
}

fn table(look: impl Fn(WorkspaceColour, &ResolvedTheme) -> WorkspaceLook) -> String {
    let mut out = String::new();
    for theme in themes() {
        for colour in colours() {
            let l = look(colour, &theme);
            out += &format!(
                "{} {} ink {:?} symbol {:?} fill {:?} lit {:?}\n",
                theme.name,
                colour.key(),
                l.ink,
                l.symbol_ink,
                l.capsule_fill,
                l.lit_fill
            );
        }
    }
    out
}

#[test]
fn every_colour_looks_as_the_fixture_pins_in_both_themes() {
    let golden = include_str!("workspace_look.golden").replace("\r\n", "\n");
    assert_eq!(table(WorkspaceLook::of), golden);
}

/// The tint moves the fill a fixed share toward the colour, alpha kept.
#[test]
fn the_capsule_tint_moves_a_fixed_share_toward_the_colour() {
    assert_eq!(tint([255; 4], [255; 3], WORKSPACE_TINT), [255; 4]);
    let ground = [0, 0, 0, 200];
    assert_eq!(
        tint(ground, [100, 200, 0], WORKSPACE_TINT),
        [12, 24, 0, 200]
    );
    let lit = tint(ground, [100, 200, 0], WORKSPACE_HOVER_TINT);
    assert_eq!(lit, [28, 56, 0, 200]);
}
