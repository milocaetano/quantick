//! The bundled surfaces as text, every byte a renderer reads off them, against
//! the dump taken at the commit before the flow pane's lights existed: the
//! bulb's off state, and Dark, paint exactly what they painted then.
//! Two deliberate edits since: Light's paper `drawing_default` is black, and
//! the depth heat ramp runs indigo to white-hot on its own stops, filling
//! cells whole from band 3 of 16 (`heat_fade_below`).
use crate::{DARK, LIGHT, ResolvedTheme, Token};
use std::collections::BTreeSet;
use std::fmt::Write;

const BEFORE: &str = include_str!("../tests/fixtures/surfaces-before-lights.txt");

/// The tokens the frozen dump names: every one that existed before the
/// lights. A token added since is not compared; a dumped key no token answers
/// to fails.
pub(crate) fn before_lights() -> BTreeSet<Token> {
    BEFORE
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, rest)| rest.starts_with('['))
        .map(|(key, _)| {
            Token::from_key(key)
                .unwrap_or_else(|| panic!("the dump names {key}, which no token answers to"))
        })
        .collect()
}

fn dump(name: &str, theme: &ResolvedTheme, out: &mut String) {
    writeln!(out, "[{name}]").unwrap();
    let named = before_lights();
    for token in Token::ALL {
        if named.contains(&token) {
            writeln!(out, "{} {:?}", token.key(), theme.color(token).to_array()).unwrap();
        }
    }
    writeln!(
        out,
        "candles {} {} {} {} {}",
        theme.candle_fill_opacity,
        theme.candle_outline_width,
        theme.candle_outline_opacity,
        theme.candle_wick_opacity,
        theme.chart_time_grid
    )
    .unwrap();
    writeln!(
        out,
        "vwap {:?}",
        theme.plot_ink("VWAP (cumulative)", "vwap")
    )
    .unwrap();
    writeln!(out, "heat {:?}", theme.footprint_heat).unwrap();
    writeln!(out, "{}", toml::to_string(&theme.orderflow).unwrap()).unwrap();
}

fn surfaces() -> String {
    let dark = ResolvedTheme::parse(DARK).unwrap();
    let light = ResolvedTheme::parse(LIGHT).unwrap();
    let mut out = String::new();
    dump("dark", &dark, &mut out);
    dump("dark.bookmap", dark.bookmap(), &mut out);
    dump("light", &light, &mut out);
    dump("light.bookmap", light.bookmap(), &mut out);
    dump("light.title_strip", light.title_strip(), &mut out);
    out
}

#[test]
fn dark_and_the_lights_off_paint_the_bytes_they_painted_before_the_lights() {
    let now = surfaces();
    for (line, (was, is)) in BEFORE.lines().zip(now.lines()).enumerate() {
        assert_eq!(was, is, "line {}", line + 1);
    }
    assert_eq!(BEFORE.lines().count(), now.lines().count());
}
