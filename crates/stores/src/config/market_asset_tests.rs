use super::*;

const SHIPPED: &str = include_str!("../../../ui-egui/config/feeds.toml");

fn shipped() -> AppConfig {
    toml::from_str(SHIPPED).expect("the shipped config parses")
}

#[test]
fn every_contract_of_a_family_is_one_asset_on_a_venue() {
    let config = shipped();
    for symbol in ["WIN$N", "WINV26", "WINZ26", "WINF27"] {
        assert_eq!(config.market_asset("metatrader-b3", symbol), "WIN*");
    }
    for symbol in ["WDO$N", "WDOV26", "WDOZ26"] {
        assert_eq!(config.market_asset("metatrader-b3", symbol), "WDO*");
    }
}

#[test]
fn a_recording_lands_on_the_family_another_feed_declares() {
    let config = shipped();
    assert_eq!(config.market_asset("replay", "WINZ26"), "WIN*");
    assert_eq!(config.market_asset("replay", "WDOV26"), "WDO*");
}

#[test]
fn an_undeclared_symbol_is_its_own_asset_and_a_mode_does_not_rename_it() {
    let config = shipped();
    assert_eq!(config.market_asset("binance", "BTCUSDT"), "BTCUSDT");
    assert_eq!(
        config.market_asset("binance-futures", "BTCUSDT.p"),
        "BTCUSDT.p"
    );
    assert_eq!(config.market_asset("binance", "NOTLISTED"), "NOTLISTED");
}

/// A pattern on one feed never captures another venue's symbol.
#[test]
fn a_real_venue_answers_only_for_itself() {
    let config = shipped();
    assert_eq!(config.market_asset("binance", "WINUSDT"), "WINUSDT");
    assert_eq!(config.market_asset("binance", "WDOGE"), "WDOGE");
}

#[test]
fn the_catalog_lists_every_venue_and_market_with_its_explicit_asset() {
    let mut config = shipped();
    let mut added = AddedSymbols::default();
    // The file ships ETHUSDT too: recorded as added before it shipped.
    added.add("binance", "ETHUSDT");
    added.add("binance", "SOLUSDT");
    config.merge_added_symbols(&added);
    let (venues, markets) = config.market_catalog(&added);
    assert_eq!(venues.len(), config.feeds.len());
    let binance = &venues[0];
    assert_eq!(
        (binance.chip, binance.bar.as_deref()),
        ('B', Some("tick:50")),
        "BTCUSDT reads tick 50 from Binance's default_bars"
    );
    let b3 = venues
        .iter()
        .find(|venue| venue.feed_id == "metatrader-b3")
        .unwrap();
    assert_eq!((b3.chip, b3.bridged, b3.bar.as_deref()), ('5', true, None));
    let win = markets
        .iter()
        .find(|market| market.symbol == "WINZ26")
        .unwrap();
    assert_eq!(win.asset, "WIN*");
    assert!(win.aliases.contains(&"ibovespa".to_owned()));
    let user_added = |symbol: &str| {
        let market = markets.iter().find(|market| market.symbol == symbol);
        market.expect("listed").user_added
    };
    assert!(user_added("SOLUSDT"));
    assert!(
        !user_added("ETHUSDT"),
        "a symbol the file ships is the config's, whatever the sidecar records"
    );
}

#[test]
fn aliases_search_every_contract_of_their_key() {
    let config = shipped();
    let b3 = config.feed("metatrader-b3").expect("the B3 feed");
    for symbol in ["WIN$N", "WINZ26"] {
        assert!(b3.asset_aliases_of(symbol).contains(&"ibovespa".to_owned()));
    }
    assert!(
        !b3.asset_aliases_of("WDO$N")
            .contains(&"ibovespa".to_owned())
    );
}

#[test]
fn an_alias_key_that_matches_nothing_is_refused() {
    let mut config = shipped();
    let feed = config
        .feeds
        .iter_mut()
        .find(|feed| feed.id == "binance")
        .expect("binance");
    feed.asset_aliases
        .insert("GHOST".to_owned(), vec!["ghost".to_owned()]);
    let error = config.validate().expect_err("an unmatched key is refused");
    assert!(error.to_string().contains("GHOST"), "{error}");
}

/// The family is for drawings: WDO's saved bubble look keeps its key.
#[test]
fn declaring_a_family_moves_no_saved_look() {
    let config = shipped();
    assert_eq!(config.bubble_asset("metatrader-b3", "WDO$N").key, "WDO$N");
}

#[test]
fn plugin_feed_uses_fallback_chip_and_bridged_flag() {
    let mut config = shipped();
    let mut plugin = FeedConfig::new("cedro", "Cedro B3", ProviderKind::Plugin, &["WINZ26"]);
    plugin.plugin_id = Some("cedro-b3".to_string());
    config.feeds.push(plugin);
    let (venues, _) = config.market_catalog(&AddedSymbols::default());
    let cedro = venues
        .iter()
        .find(|venue| venue.feed_id == "cedro")
        .expect("plugin venue listed");
    assert_eq!(cedro.chip, 'P');
    assert!(cedro.bridged);
    assert_eq!(cedro.kind, VenueKind::Live);
}

/// The lock's keys name no venue: the feeds that offer the symbol answer, and
/// a contract nobody offers any more goes to the family declared for it.
#[test]
fn a_lock_key_follows_the_family_its_own_feed_declares() {
    let feed = |id: &str, symbols: &[&str], families: &[&str]| {
        let mut feed = FeedConfig::new(id, id, ProviderKind::Plugin, symbols);
        feed.asset_families = families.iter().map(ToString::to_string).collect();
        feed
    };
    let mut keyed = feed("keyed", &["DOLZ26"], &["DOL*"]);
    (keyed.symbol_bubble_presets).insert("DO*".to_owned(), "any".to_owned());
    let mut config = AppConfig::with_feeds(
        "b3",
        "WINZ26",
        vec![
            feed("b3", &["WINZ26", "WING27"], &["WIN*"]),
            feed("crypto", &["WINUSDT"], &[]),
            keyed,
        ],
    );
    let cases: [(&str, &[&str]); 7] = [
        ("WINZ26", &["WIN*"]),
        ("WINV26", &["WIN*"]),
        ("WINUSDT", &[]),
        ("WIN*", &[]),
        ("DO*", &["DOL*"]),
        ("PETR4", &[]),
        ("", &[]),
    ];
    for (held, families) in cases {
        let found: Vec<String> = config.lock_families_of(held).into_iter().collect();
        assert_eq!(found, families, "{held}");
    }
    for feed in &mut config.feeds {
        feed.asset_families.clear();
    }
    assert!(config.lock_families_of("WINZ26").is_empty());
}

/// A market's key names its venue, so only that venue's families count; a
/// recording has none of its own and takes any feed's.
#[test]
fn a_market_key_follows_the_families_of_its_venue() {
    let mut config = shipped();
    let b3 = config
        .feeds
        .iter_mut()
        .find(|feed| feed.id == "metatrader-b3");
    let b3 = b3.expect("the B3 feed");
    (b3.symbol_bubble_presets).insert("W*".to_owned(), "mini index regions".to_owned());
    let cases: [(&str, &str, &[&str]); 7] = [
        ("metatrader-b3", "WDOZ26", &["WDO*"]),
        ("metatrader-b3", "WDOV19", &["WDO*"]),
        ("metatrader-b3", "W*", &["WDO*"]),
        ("metatrader-b3", "WDO*", &[]),
        ("metatrader-b3", "WINZ26", &[]),
        ("binance", "WDOGE", &[]),
        ("replay", "WDOZ26", &["WDO*"]),
    ];
    for (venue, held, families) in cases {
        let found: Vec<String> = config.market_families_of(venue, held).into_iter().collect();
        assert_eq!(found, families, "{venue} {held}");
    }
}
