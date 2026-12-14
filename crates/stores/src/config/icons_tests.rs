use super::*;

fn feed(icons: &str) -> FeedConfig {
    toml::from_str(&format!(
        "id = \"b3\"\nname = \"B3\"\nprovider = \"metatrader\"\n\
             symbols = [\"WINZ26\", \"WDOZ26\", \"WIN$N\"]\nsymbol_icons = {icons}\n"
    ))
    .expect("fixture feed")
}

#[test]
fn an_exact_key_wins_over_its_family_and_others_have_none() {
    let feed = feed(
        "{ \"WIN*\" = { glyph = \"W\", colour = \"#3B4250\" }, \
             \"WIN$N\" = { glyph = \"N\", colour = \"#102030\" } }",
    );
    assert_eq!(feed.asset_icon("WINZ26"), Some(("W", [0x3B, 0x42, 0x50])));
    assert_eq!(feed.asset_icon("WIN$N"), Some(("N", [0x10, 0x20, 0x30])));
    assert_eq!(feed.asset_icon("WDOZ26"), None);
    assert!(feed.validate_icons().is_ok());
}

#[test]
fn a_bad_colour_a_long_glyph_or_a_key_matching_nothing_is_refused() {
    for (icons, refusal) in [
        (
            "{ \"WIN*\" = { glyph = \"W\", colour = \"3B4250\" } }",
            "#RRGGBB",
        ),
        (
            "{ \"WIN*\" = { glyph = \"W\", colour = \"#3B42ZZ\" } }",
            "#RRGGBB",
        ),
        (
            "{ \"WIN*\" = { glyph = \"WIN\", colour = \"#3B4250\" } }",
            "glyph",
        ),
        (
            "{ \"WIN*\" = { glyph = \"\", colour = \"#3B4250\" } }",
            "glyph",
        ),
        (
            "{ \"BTC\" = { glyph = \"B\", colour = \"#F7931A\" } }",
            "matches none",
        ),
    ] {
        let error = feed(icons).validate_icons().unwrap_err();
        assert!(error.to_string().contains(refusal), "{icons}: {error}");
    }
}

/// A searched market the feed does not list, BTCBRL beside BTCUSDT,
/// wears its asset's icon from the shipped family key.
#[test]
fn a_searched_market_wears_its_assets_icon_from_the_shipped_config() {
    let config: crate::config::AppConfig =
        toml::from_str(crate::config::EMBEDDED_DEFAULT).expect("the shipped config parses");
    for (feed, symbol) in [("binance", "BTCBRL"), ("binance-futures", "BTCUSDT.p")] {
        let feed = config.feed(feed).expect("shipped feed");
        assert_eq!(
            feed.asset_icon(symbol),
            Some(("B", [0xF7, 0x93, 0x1A])),
            "{symbol}"
        );
    }
}
