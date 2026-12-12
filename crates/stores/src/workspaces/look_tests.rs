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

#[test]
fn the_look_matches_the_old_helpers() {
    let old = |colour: WorkspaceColour, theme: &ResolvedTheme| WorkspaceLook {
        ink: colour.rgb(theme.dark),
        symbol_ink: symbol_ink(colour, theme),
        capsule_fill: capsule_fill(colour, theme, false),
        lit_fill: capsule_fill(colour, theme, true),
    };
    let text = table(old);
    if std::env::var_os("WRITE_LOOK_GOLDEN").is_some() {
        std::fs::write("src/workspaces/workspace_look.golden", &text).unwrap();
    }
    assert_eq!(table(WorkspaceLook::of), text);
}
