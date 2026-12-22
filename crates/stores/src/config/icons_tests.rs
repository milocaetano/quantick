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

/// Every malformed colour is refused by name; a good one reads the same in
/// either case.
#[test]
fn an_icon_colour_is_a_hash_and_six_hex_digits() {
    let coloured = |colour: &str| {
        feed(&format!(
            "{{ \"WIN*\" = {{ glyph = \"W\", colour = \"{colour}\" }} }}"
        ))
    };
    for bad in [
        "#+1+2+3", "#zz3031", "#d6303", "#d630311", "d63031", "#d63é1",
    ] {
        let feed = coloured(bad);
        assert_eq!(feed.asset_icon("WINZ26"), None, "{bad}");
        let error = feed.validate_icons().unwrap_err().to_string();
        let refusal = format!("the icon colour '{bad}', which is not #RRGGBB");
        assert!(error.contains(&refusal), "{error}");
    }
    for good in ["#AB12EF", "#ab12ef"] {
        let feed = coloured(good);
        assert!(feed.validate_icons().is_ok(), "{good}");
        assert_eq!(feed.asset_icon("WINZ26"), Some(("W", [0xAB, 0x12, 0xEF])));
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
