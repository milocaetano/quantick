use super::loading::{parse, parse_with_additions};
use super::*;
use quantick_engine::bar_registry::definitions::{TICK, TIME, TRADES};

/// Every shipped feed names its tab code; a feed without one tags its
/// tabs with its name's initials, and an unknown id with the id's.
/// The plugins quantick ships, from their folders in this repository.
pub(crate) fn shipped_plugins() -> crate::plugins::PluginRegistry {
    let folders = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    crate::plugins::PluginRegistry::discover(&folders)
}

#[test]
fn a_tab_code_comes_from_the_config_and_falls_back_to_the_initials() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    assert!(config.feeds.iter().all(|feed| feed.short_name.is_some()));
    assert_eq!(config.feed_code("hyperliquid"), "HL");
    assert_eq!(config.feed_code("metatrader-b3"), "MT5");
    config.feeds[0].short_name = None;
    config.feeds[0].name = "MetaTrader 5 \u{2014} Tickmill".to_owned();
    let first = config.feeds[0].id.clone();
    assert_eq!(config.feed_code(&first), "M5T");
    assert_eq!(config.feed_code("nowhere"), "N");
}

#[test]
fn a_new_feed_reads_as_the_minimal_four_key_declaration() {
    let declared: FeedConfig = toml::from_str(
        "id = \"b3\"\nname = \"B3\"\nprovider = \"metatrader\"\n\
             symbols = [\"WINZ26\", \"WDOZ26\"]\n",
    )
    .expect("minimal feed parses");
    let built = FeedConfig::new("b3", "B3", "metatrader", &["WINZ26", "WDOZ26"]);
    assert_eq!(built, declared);
}

#[test]
fn venue_initials_are_short_uppercase_and_deterministic() {
    assert_eq!(venue_initials("MetaTrader 5 \u{2014} Tickmill"), "M5T");
    assert_eq!(venue_initials("binance futures"), "BF");
    assert_eq!(venue_initials("a b c d e f"), "ABCD");
    assert_eq!(venue_initials("Hyperliquid (perps)"), "HP");
    assert_eq!(venue_initials(" \u{2014} "), "");
}

/// The catalog the app runs on is the file's list plus the user's, in
/// that order and without repeats.
#[test]
fn added_symbols_land_after_the_config_list_without_repeating_it() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    let feed = config.feeds[0].id.clone();
    let shipped = config.feeds[0].symbols.clone();
    let mut added = AddedSymbols::default();
    // One brand new, and one the config already ships.
    added.add(&feed, "WINQ26");
    added.add(&feed, &shipped[0]);

    config.merge_added_symbols(&added);

    let merged = &config.feeds[0].symbols;
    assert_eq!(
        &merged[..shipped.len()],
        &shipped[..],
        "what the file ships stays where it is"
    );
    assert_eq!(
        merged.last().map(String::as_str),
        Some("WINQ26"),
        "and the addition lands after it"
    );
    assert_eq!(
        merged.iter().filter(|s| *s == &shipped[0]).count(),
        1,
        "adding one the config already has changes nothing"
    );
    assert_eq!(
        config.feeds[0].shipped_symbols, shipped,
        "the file's own list is kept apart from the additions"
    );
}

/// A file the app wrote must never be able to stop the app starting.
///
/// The picker refuses an addition that would not validate, so reaching
/// this needs a hand-edited sidecar — or a config that changed underneath
/// one that was fine when it was written. Either way the additions go, the
/// warning names the file that actually went wrong, and the chart opens.
#[test]
fn a_sidecar_that_breaks_the_port_cross_check_does_not_stop_the_launch() {
    let text = "\
            default_feed = \"tickmill\"\n\
            default_symbol = \"US500\"\n\
            [[feeds]]\n\
            id = \"tickmill\"\n\
            name = \"MetaTrader 5 — Tickmill\"\n\
            provider = \"metatrader\"\n\
            symbols = [\"US500\"]\n\
            [[feeds]]\n\
            id = \"b3\"\n\
            name = \"MetaTrader 5 — B3\"\n\
            provider = \"metatrader\"\n\
            symbols = [\"WIN$N\"]\n\
            [metatrader]\n\
            listen_addr = \"127.0.0.1:9100\"\n\
            [metatrader.ports]\n\
            US500 = 9102\n";

    // On its own the config is fine: one feed offers the mapped symbol.
    assert!(parse(text, ConfigSource::Embedded, &AddedSymbols::default()).is_ok());

    // The sidecar makes a second MetaTrader feed offer it, and one port
    // cannot carry two feeds — the cross-check rejects the merged catalog.
    let mut added = AddedSymbols::default();
    added.add("b3", "US500");
    assert!(
        parse(text, ConfigSource::Embedded, &added).is_err(),
        "the merged catalog really is invalid; the repair below is not vacuous"
    );

    let repaired = parse_with_additions(
        text,
        ConfigSource::Embedded,
        &added,
        std::path::Path::new("quantick-symbols.toml"),
    )
    .expect("a bad sidecar costs its entries, not the launch");
    assert_eq!(
        repaired.feed("b3").expect("the feed").symbols,
        ["WIN$N"],
        "the poisoning addition was dropped"
    );
    assert!(repaired.validate().is_ok());
}

/// A config that is broken on its own is still a hard error: that file is
/// the user's, and quietly running on something else would be worse.
#[test]
fn a_config_broken_without_the_sidecar_still_fails() {
    let text = "\
            default_feed = \"mt\"\n\
            default_symbol = \"NOPE\"\n\
            [[feeds]]\n\
            id = \"mt\"\n\
            name = \"MetaTrader 5\"\n\
            provider = \"metatrader\"\n\
            symbols = [\"WIN$N\"]\n";
    let mut added = AddedSymbols::default();
    added.add("mt", "WINQ26");

    assert!(
        parse_with_additions(
            text,
            ConfigSource::Embedded,
            &added,
            std::path::Path::new("quantick-symbols.toml"),
        )
        .is_err(),
        "dropping the additions cannot fix a default_symbol nothing offers"
    );
}

/// A symbol is matched by exact string against what a venue calls an
/// instrument, so padding is a silent mismatch — in the config or in
/// anything the sidecar merged into it.
#[test]
fn padded_and_empty_catalog_symbols_are_rejected() {
    let base = "\
            default_feed = \"a\"\n\
            default_symbol = \"AAA\"\n\
            [[feeds]]\n\
            id = \"a\"\n\
            name = \"A\"\n\
            provider = \"binance\"\n\
            symbols = [\"AAA\"]\n";
    assert!(parse(base, ConfigSource::Embedded, &AddedSymbols::default()).is_ok());

    for bad in [" AAA", "AAA ", "  ", ""] {
        let mut added = AddedSymbols::default();
        added.add("a", bad);
        let error = parse(base, ConfigSource::Embedded, &added)
            .expect_err("a padded or empty symbol is not a symbol");
        assert!(
            format!("{error}").contains("symbol"),
            "the message has to say what is wrong: {error}"
        );
    }
}

/// A feed that was renamed or dropped should cost its additions, never the
/// launch.
#[test]
fn added_symbols_for_an_unknown_feed_are_ignored() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    let before = config.feeds.clone();
    let mut added = AddedSymbols::default();
    added.add("a-feed-that-was-renamed", "WINQ26");

    config.merge_added_symbols(&added);

    assert_eq!(config.feeds, before, "nothing was invented for a dead id");
    assert!(config.validate().is_ok(), "and the config still loads");
}

/// The merge runs before validation, so an addition is checked like any
/// other symbol — which is what lets a mapped MetaTrader port find it.
#[test]
fn an_added_metatrader_symbol_reaches_the_port_cross_check() {
    let text = "\
            default_feed = \"mt\"\n\
            default_symbol = \"WIN$N\"\n\
            [[feeds]]\n\
            id = \"mt\"\n\
            name = \"MetaTrader 5\"\n\
            provider = \"metatrader\"\n\
            symbols = [\"WIN$N\"]\n\
            [metatrader]\n\
            listen_addr = \"127.0.0.1:9100\"\n\
            [metatrader.ports]\n\
            WINQ26 = 9101\n";

    // Without the addition the map names a symbol no feed offers, which is
    // exactly the mistake the cross-check exists to catch.
    let bare = parse(text, ConfigSource::Embedded, &AddedSymbols::default());
    assert!(
        bare.is_err(),
        "a port mapping a symbol nothing offers is a config error"
    );

    let mut added = AddedSymbols::default();
    added.add("mt", "WINQ26");
    let config = parse(text, ConfigSource::Embedded, &added)
        .expect("the addition makes the mapping legitimate");
    assert!(config.feeds[0].symbols.iter().any(|s| s == "WINQ26"));
    assert_eq!(
        config.metatrader.endpoint_for("WINQ26").listen_addr,
        "127.0.0.1:9101",
        "and the added contract listens on its own port"
    );
    assert_eq!(
        config.metatrader.endpoint_for("WIN$N").listen_addr,
        "127.0.0.1:9100",
        "while an unmapped symbol keeps the shared one"
    );
}

/// The shipped default is two charts: a timeframe pane for context beside
/// a flow pane reading the tape by tick (user decision 2026-08-07).
///
/// Asserted on the file rather than trusted to a comment in it, because
/// "what does quantick open on" is the first impression the product makes
/// and nothing else in the suite would notice it changing.
#[test]
fn the_shipped_default_opens_two_charts_with_the_flow_pane_on_tick_bars() {
    let config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    let opening = config
        .feed(&config.default_feed)
        .expect("default_feed is validated to exist");

    assert_eq!(
        opening.default_layout,
        Some(DeclaredLayout::TimeAndFlow),
        "the default open is the timeframe chart beside the flow chart"
    );
    assert_eq!(
        config.startup_spec_for(&config.default_feed),
        Some(TICK.of(50)),
        "and the flow chart reads the tape by tick, not by the clock"
    );
}

/// The shipped config, its first feed's id and that feed's first symbol.
fn shipped_feed() -> (AppConfig, String, String) {
    let config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    let feed = config.feeds[0].id.clone();
    let symbol = config.feeds[0].symbols[0].clone();
    (config, feed, symbol)
}

/// Each refusal names its own reason and changes nothing. A feed must
/// keep at least one symbol (`validate` rejects an empty list), but a
/// one-symbol feed asked to drop a symbol it never had says it does not
/// list it; an unknown feed is never one that offers or lacks the symbol.
#[test]
fn each_refused_symbol_edit_names_its_reason_and_changes_nothing() {
    use SymbolEditRefusal::{AlreadyOffered, LastSymbol, NotListed, UnknownFeed};
    // (add?, unknown feed?, symbol: None = the feed's own, one-symbol feed?, refusal)
    let cases = [
        (true, true, Some("NEWUSDT"), false, UnknownFeed),
        (false, true, None, false, UnknownFeed),
        (true, false, None, false, AlreadyOffered),
        (false, false, Some("NOPE"), true, NotListed),
        (false, false, None, true, LastSymbol),
    ];
    for (add, unknown, symbol, one_symbol, refusal) in cases {
        let (mut config, feed, own) = shipped_feed();
        if one_symbol {
            config.feeds[0].symbols.truncate(1);
        }
        let feed = if unknown {
            "no-such-feed"
        } else {
            feed.as_str()
        };
        let symbol = symbol.unwrap_or(&own);
        let before = config.feeds.clone();
        let refused = if add {
            config.add_symbol(feed, symbol)
        } else {
            config.remove_symbol(feed, symbol)
        };
        assert_eq!(refused, Err(refusal), "add={add} {feed} {symbol}");
        assert_eq!(config.feeds, before, "a refusal changes nothing");
    }
}

#[test]
fn an_accepted_edit_adds_then_removes_the_symbol() {
    let (mut config, feed, _) = shipped_feed();

    assert_eq!(config.add_symbol(&feed, "NEWUSDT"), Ok(()));
    assert!(config.feeds[0].symbols.iter().any(|s| s == "NEWUSDT"));
    assert_eq!(config.remove_symbol(&feed, "NEWUSDT"), Ok(()));
    assert!(!config.feeds[0].symbols.iter().any(|s| s == "NEWUSDT"));
}

#[test]
fn resolving_a_symbol_keeps_a_valid_one_and_falls_back_otherwise() {
    let config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("the shipped config");
    let feed = config.feeds.first().expect("the shipped config has feeds");
    let (id, first) = (feed.id.clone(), feed.symbols[0].clone());

    assert_eq!(
        config.resolve_symbol(&id, &first),
        Some(first.clone()),
        "a symbol the feed offers is kept"
    );
    assert_eq!(
        config.resolve_symbol(&id, "NOT-A-SYMBOL"),
        Some(first),
        "one it does not falls back to the feed's first"
    );
    assert_eq!(
        config.resolve_symbol("not-a-feed", "ANY"),
        None,
        "an unknown feed resolves nothing, so the caller leaves the
             selection where it is rather than inventing one"
    );
}

#[test]
fn embedded_default_parses_and_validates() {
    let config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("embedded default");
    assert_eq!(config.default_feed, "binance");
    assert_eq!(
        config
            .feeds
            .iter()
            .map(|feed| feed.id.as_str())
            .collect::<Vec<_>>(),
        [
            "binance",
            "binance-futures",
            "hyperliquid",
            "metatrader-tickmill",
            "metatrader-b3"
        ]
    );
    let binance = config.feed("binance").expect("binance feed");
    assert_eq!(binance.provider, "binance");
    assert!(binance.symbols.contains(&"BTCUSDT".to_string()));
    assert!(binance.symbols.contains(&"ETHUSDT".to_string()));

    let hyperliquid = config.feed("hyperliquid").expect("Hyperliquid feed");
    assert_eq!(hyperliquid.provider, "hyperliquid");
    assert_eq!(hyperliquid.symbols, ["BTC", "ETH", "HYPE", "SOL", "ZEC"]);
    // Its facts are the shipped plugin's.
    let mut installed = config.clone();
    installed.register_installed_plugins(&shipped_plugins());
    let hyperliquid = installed.feed("hyperliquid").expect("Hyperliquid feed");
    assert_eq!(
        FeedCapabilities::from(hyperliquid.manifest().starting_capabilities),
        FeedCapabilities {
            transport: true,
            book_capture: true,
            traded_volume: true,
            ohlcv_history: true,
            native_candle_intervals: true,
            ..FeedCapabilities::none()
        }
    );
    assert_eq!(config.side_note("hyperliquid"), None);

    // One terminal serves one account, so the two brokers are two feeds
    // rather than one list that half-resolves whoever is logged in.
    let b3 = config.feed("metatrader-b3").expect("B3 feed");
    assert_eq!(b3.provider, "metatrader");
    assert_eq!(b3.symbols, ["WIN$N", "WDO$N", "WINV26", "WINZ26", "WING27"]);
    assert_eq!(b3.next_contract("WINV26"), Some("WINZ26"));
    assert_eq!(b3.next_contract("WINZ26"), Some("WING27"));
    assert_eq!(b3.next_contract("WIN$N"), None, "an alias never rolls");
    let tickmill = config.feed("metatrader-tickmill").expect("Tickmill feed");
    assert_eq!(tickmill.provider, "metatrader");
    assert_eq!(tickmill.symbols, ["XAUUSD", "US500", "US30"]);
    assert_eq!(config.metatrader.side_source, Mt5SideSource::TickRule);
    assert_eq!(config.metatrader.listen_addr, "127.0.0.1:9100");

    // The Tickmill symbols each own a port, so they stream together.
    assert_eq!(
        config.metatrader.endpoint_for("XAUUSD").listen_addr,
        "127.0.0.1:9101"
    );
    assert_eq!(
        config.metatrader.endpoint_for("US500").listen_addr,
        "127.0.0.1:9102"
    );
    assert_eq!(
        config.metatrader.endpoint_for("US30").listen_addr,
        "127.0.0.1:9103"
    );
    // The B3 pair shares the default, which is the honest shape of "one
    // terminal, one account, one at a time".
    assert_eq!(
        config.metatrader.endpoint_for("WIN$N").listen_addr,
        "127.0.0.1:9100"
    );

    // Both MetaTrader feeds open on the mini index look. Every crypto market
    // opens on one look, declared per symbol: a symbol a crypto feed does
    // not list keeps the operator's look.
    assert_eq!(b3.bubble_preset.as_deref(), Some("mini index regions"));
    assert_eq!(
        tickmill.bubble_preset.as_deref(),
        Some("mini index regions")
    );
    let futures = config.feed("binance-futures").expect("USD-M feed");
    for crypto in [binance, futures, hyperliquid] {
        assert_eq!(crypto.bubble_preset, None, "{}", crypto.id);
    }
    // The mini index has an entry of its own; the mini dollar beside it
    // falls back to the feed-wide look.
    assert_eq!(
        b3.bubble_preset_for("WIN$N").as_deref(),
        Some("mini index regions")
    );
    assert_eq!(
        b3.bubble_preset_for("WINV26").as_deref(),
        Some("mini index regions")
    );
    assert_eq!(
        b3.bubble_preset_for("WDO$N").as_deref(),
        Some("mini index regions")
    );
    for crypto in [binance, futures, hyperliquid] {
        for symbol in &crypto.symbols {
            assert_eq!(
                crypto.bubble_preset_for(symbol).as_deref(),
                Some("Crypto default"),
                "{}/{symbol}",
                crypto.id
            );
        }
        assert_eq!(crypto.bubble_preset_for("WDOX26"), None, "{}", crypto.id);
    }

    // The default open is the split: timeframe context beside the flow
    // chart (user decision 2026-08-06). The other feeds declare nothing
    // and open on the factory flow pane.
    assert_eq!(binance.default_layout, Some(DeclaredLayout::TimeAndFlow));
    assert_eq!(hyperliquid.default_layout, None);
    assert_eq!(tickmill.default_layout, None);
    assert_eq!(b3.default_layout, None);
}

#[test]
fn startup_selection_override_preserves_the_whole_catalog() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("embedded default");
    let feeds_before = config.feeds.clone();
    let metatrader_before = config.metatrader.clone();

    apply_startup_selection(&mut config, Some("hyperliquid"), Some("BTC"))
        .expect("valid startup selection");

    assert_eq!(config.default_feed, "hyperliquid");
    assert_eq!(config.default_symbol, "BTC");
    assert_eq!(config.feeds, feeds_before, "the catalog is not an override");
    assert_eq!(config.metatrader, metatrader_before);
    assert_eq!(
        config
            .feeds
            .iter()
            .map(|feed| feed.id.as_str())
            .collect::<Vec<_>>(),
        [
            "binance",
            "binance-futures",
            "hyperliquid",
            "metatrader-tickmill",
            "metatrader-b3"
        ]
    );
}

#[test]
fn startup_selection_rejects_an_unknown_feed_without_mutating_config() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("embedded default");
    let before = config.clone();

    let error =
        apply_startup_selection(&mut config, Some("ghost"), Some("BTC")).expect_err("unknown feed");

    assert_eq!(config, before, "failed selection is atomic");
    assert_eq!(
        error.to_string(),
        "QUANTICK_DEFAULT_FEED='ghost' is not a configured feed; available feeds: \
             binance, binance-futures, hyperliquid, metatrader-tickmill, metatrader-b3"
    );
}

#[test]
fn startup_selection_rejects_a_symbol_outside_the_selected_feed() {
    let mut config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("embedded default");
    let before = config.clone();

    let error = apply_startup_selection(&mut config, Some("hyperliquid"), Some("BTCUSDT"))
        .expect_err("symbol belongs to Binance, not Hyperliquid");

    assert_eq!(config, before, "failed selection is atomic");
    assert_eq!(
        error.to_string(),
        "QUANTICK_DEFAULT_SYMBOL='BTCUSDT' is not offered by feed 'hyperliquid'; available symbols: BTC, ETH, HYPE, SOL, ZEC"
    );
}

#[test]
fn an_empty_bubble_preset_is_a_config_error() {
    let text = r#"
            default_feed = "b"
            default_symbol = "AAA"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["AAA"]
            bubble_preset = "  "
        "#;
    let err =
        parse(text, ConfigSource::Embedded, &AddedSymbols::default()).expect_err("blank name");
    assert!(
        err.to_string().contains("bubble_preset"),
        "the message names the field: {err}"
    );
}

/// An unknown preset name is ignored at runtime with only a log line as
/// its symptom — for the WIN$N declaration that would silently disable
/// the whole regional read. The shipped config and the shipped presets
/// file are held together here instead.
#[test]
fn every_declared_bubble_preset_resolves_in_the_shipped_presets_file() {
    let presets = crate::bubble_presets::parse(include_str!("../../ui-egui/config/bubbles.toml"))
        .expect("shipped presets file");
    let config = parse(
        EMBEDDED_DEFAULT,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("embedded default");
    for feed in &config.feeds {
        let declared = feed
            .bubble_preset
            .iter()
            .chain(feed.symbol_bubble_presets.values());
        for name in declared {
            assert!(
                presets.get(name).is_some(),
                "feed '{}' declares bubble preset '{name}', which the shipped \
                     bubbles.toml does not define",
                feed.id
            );
        }
    }
}

#[test]
fn a_symbol_preset_for_an_unoffered_symbol_is_a_config_error() {
    let text = r#"
            default_feed = "b"
            default_symbol = "AAA"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["AAA"]
            symbol_bubble_presets = { "GHOST" = "default" }
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("key names no symbol of the feed");
    assert!(
        err.to_string().contains("GHOST"),
        "the message names the key: {err}"
    );
}

#[test]
fn a_family_pattern_must_match_an_offered_symbol() {
    let text = |key: &str| {
        format!(
            r#"
            default_feed = "b"
            default_symbol = "WINV26"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["WINV26"]
            symbol_bubble_presets = {{ "{key}" = "default" }}
        "#
        )
    };
    for key in ["WDO*", "*"] {
        let err = parse(&text(key), ConfigSource::Embedded, &AddedSymbols::default())
            .expect_err("a pattern naming no offered symbol");
        assert!(err.to_string().contains(key), "{err}");
    }
    let config = parse(
        &text("WIN*"),
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect("a family pattern matching an offered symbol");
    let feed = config.feed("b").expect("feed");
    assert_eq!(feed.bubble_asset("WINZ26").key, "WIN*");
    assert_eq!(feed.bubble_asset("WDO$N").key, "WDO$N");
}

#[test]
fn an_empty_symbol_preset_name_is_a_config_error() {
    let text = r#"
            default_feed = "b"
            default_symbol = "AAA"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["AAA"]
            symbol_bubble_presets = { "AAA" = "  " }
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("blank preset name");
    assert!(
        err.to_string().contains("AAA"),
        "the message names the symbol: {err}"
    );
}

#[test]
fn provider_lookup_by_id() {
    let (config, _) = sample();
    assert_eq!(config.provider_of("binance"), Some("binance"));
    assert_eq!(config.provider_of("nope"), None);
}

#[test]
fn side_note_labels_inferred_sides_and_stays_silent_on_venue_truth() {
    let (config, _) = sample();
    // Binance reports true aggressor sides — nothing to disclaim.
    assert_eq!(config.side_note("binance"), None);
    assert_eq!(config.side_note("nope"), None);

    let text = r#"
            default_feed = "mt"
            default_symbol = "WINQ26"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["WINQ26"]
        "#;
    let mut config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(
        config.side_note("mt"),
        Some("side: inferred (tick rule)"),
        "the tick-rule default must be disclosed"
    );
    config.metatrader.side_source = Mt5SideSource::Flags;
    assert_eq!(config.side_note("mt"), Some("side: broker flags"));
}

/// A recording's note wins; then a quote-only venue discloses that its
/// prints are derived, in a label short enough to sit beside the status
/// bar's readouts with the story on hover; then the side note.
#[test]
fn print_note_discloses_a_recording_then_quote_derived_prints_then_sides() {
    let (mut config, _) = sample();
    config.register_installed_plugins(&shipped_plugins());
    let replay = || Some("replay".to_owned());
    assert_eq!(
        config.print_note("binance", replay(), false),
        Some(("replay".to_owned(), None)),
        "a recording's note comes first"
    );
    assert_eq!(
        config.print_note("binance", None, true),
        None,
        "true trades"
    );
    assert_eq!(config.print_note("nope", None, false), None, "no provider");

    let (label, hover) = config
        .print_note("binance", None, false)
        .expect("a quote-only venue discloses itself");
    assert_eq!(label, "prints: quote-derived");
    assert!(label.len() < 25, "the label has to fit beside the readouts");
    assert!(
        hover.is_some_and(|text| text.contains("one synthetic print per tick")),
        "the hover explains what a quote-derived print is"
    );
}

#[test]
fn provider_names_are_read_in_lowercase() {
    let text = r#"
            default_feed = "mt"
            default_symbol = "EURUSD"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["EURUSD"]
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(config.provider_of("mt"), Some("metatrader"));
    // No [metatrader] section: defaults apply.
    assert_eq!(config.metatrader, MetaTraderSettings::default());
}

#[test]
fn metatrader_settings_are_read_from_their_section() {
    let text = r#"
            default_feed = "mt"
            default_symbol = "WIN$N"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["WIN$N"]
            [metatrader]
            listen_addr = "127.0.0.1:9200"
            side_source = "flags"
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(config.metatrader.listen_addr, "127.0.0.1:9200");
    assert_eq!(config.metatrader.side_source, Mt5SideSource::Flags);
}

#[test]
fn ports_are_read_from_their_sub_table() {
    let text = r#"
            default_feed = "mt"
            default_symbol = "XAUUSD"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["XAUUSD", "US500"]
            [metatrader]
            listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            XAUUSD = 9101
            US500 = 9102
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(
        config.metatrader.ports,
        BTreeMap::from([("XAUUSD".to_string(), 9101), ("US500".to_string(), 9102)])
    );
    // Absent, the map is simply empty: every symbol shares listen_addr,
    // exactly as before the field existed.
    assert!(MetaTraderSettings::default().ports.is_empty());
}

/// Parse a config whose `[metatrader]` section is `section`.
fn with_metatrader(section: &str) -> Result<AppConfig, ConfigError> {
    let text = format!(
        r#"
            default_feed = "mt"
            default_symbol = "XAUUSD"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["XAUUSD", "US500"]
            [metatrader]
            {section}
        "#
    );
    parse(&text, ConfigSource::Embedded, &AddedSymbols::default())
}

#[test]
fn two_symbols_may_not_share_a_port() {
    // The collision that would otherwise surface as one chart streaming
    // and the other silently refusing every connection.
    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            US500 = 9101
            XAUUSD = 9101"#,
    )
    .expect_err("duplicate port");
    let message = err.to_string();
    assert!(message.contains("[metatrader.ports]"), "{message}");
    assert!(message.contains("9101"), "{message}");
    assert!(
        message.contains("US500") && message.contains("XAUUSD"),
        "both claimants are named: {message}"
    );
}

#[test]
fn a_mapped_port_may_not_be_the_default_one() {
    // Subtler than a duplicate: it collides with whichever *unmapped*
    // symbol is streaming, which the map does not list at all.
    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            XAUUSD = 9100"#,
    )
    .expect_err("collides with the default");
    let message = err.to_string();
    assert!(message.contains("listen_addr"), "{message}");
    assert!(message.contains("XAUUSD"), "{message}");
}

#[test]
fn a_mapped_port_must_be_one_an_ea_can_dial() {
    // Port 0 binds whatever the OS hands out. Fine for a test harness that
    // reads the bound address back; useless in a file an EA is configured
    // against by hand.
    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            XAUUSD = 0"#,
    )
    .expect_err("port 0");
    assert!(err.to_string().contains("XAUUSD"), "{err}");

    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            "  " = 9101"#,
    )
    .expect_err("empty symbol");
    assert!(err.to_string().contains("[metatrader.ports]"), "{err}");
}

#[test]
fn a_listen_addr_that_cannot_bind_is_reported_at_load() {
    // It would otherwise only show up as MT5_BIND_FAILED, minutes later,
    // in a log nobody has open.
    let err = with_metatrader(r#"listen_addr = "9100""#).expect_err("no host");
    let message = err.to_string();
    assert!(message.contains("listen_addr"), "{message}");
    assert!(message.contains("host:port"), "{message}");

    // Port 0 is rejected here for the same reason it is in the map: every
    // unmapped symbol lands on this address, and an ephemeral port is not
    // something an EA can be configured against.
    let err = with_metatrader(r#"listen_addr = "127.0.0.1:0""#).expect_err("ephemeral port");
    let message = err.to_string();
    assert!(message.contains("listen_addr"), "{message}");
    assert!(message.contains("port 0"), "{message}");

    // And the ordinary one still loads.
    assert!(with_metatrader(r#"listen_addr = "127.0.0.1:9100""#).is_ok());
}

#[test]
fn a_mapped_symbol_must_be_one_a_metatrader_feed_offers() {
    // A typo here has no symptom at all: the symbol silently falls back to
    // the shared port and fights whatever is already on it.
    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            XAUUSDD = 9101"#,
    )
    .expect_err("typo'd symbol");
    let message = err.to_string();
    assert!(message.contains("XAUUSDD"), "{message}");
    assert!(message.contains("no metatrader feed offers"), "{message}");

    // Padding is the same failure wearing a disguise — a feed's symbol
    // list carries none, so the key would never match.
    let err = with_metatrader(
        r#"listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            "XAUUSD " = 9101"#,
    )
    .expect_err("padded key");
    assert!(err.to_string().contains("whitespace"), "{err}");
}

#[test]
fn a_symbol_two_metatrader_feeds_offer_cannot_be_mapped() {
    // Two brokers both quoting US500 is ordinary. Mapping it gives both one
    // port, and the map looks perfectly well-formed while they fight.
    let text = r#"
            default_feed = "tickmill"
            default_symbol = "US500"
            [[feeds]]
            id = "tickmill"
            name = "Tickmill"
            provider = "metatrader"
            symbols = ["US500"]
            [[feeds]]
            id = "other-broker"
            name = "Other"
            provider = "metatrader"
            symbols = ["US500"]
            [metatrader]
            listen_addr = "127.0.0.1:9100"
            [metatrader.ports]
            US500 = 9102
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("two feeds claim US500");
    let message = err.to_string();
    assert!(message.contains("US500"), "{message}");
    assert!(
        message.contains("tickmill") && message.contains("other-broker"),
        "both claimants are named: {message}"
    );

    // The same two feeds are fine as long as the shared symbol is not
    // mapped — they simply cannot stream at the same time.
    let unmapped = text.replace("[metatrader.ports]\n            US500 = 9102", "");
    assert!(parse(&unmapped, ConfigSource::Embedded, &AddedSymbols::default()).is_ok());
}

#[test]
fn bridge_autostart_is_on_by_default_and_overridable() {
    let defaults = MetaTraderSettings::default();
    assert!(defaults.bridge_autostart);
    assert_eq!(defaults.bridge_command.first().unwrap(), "python");

    let text = r#"
            default_feed = "mt"
            default_symbol = "WINQ26"
            [[feeds]]
            id = "mt"
            name = "MetaTrader 5"
            provider = "metatrader"
            symbols = ["WINQ26"]
            [metatrader]
            bridge_autostart = false
            bridge_command = ["py", "-3", "bridge/mt5/quantick_bridge.py"]
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert!(!config.metatrader.bridge_autostart);
    assert_eq!(
        config.metatrader.bridge_command,
        ["py", "-3", "bridge/mt5/quantick_bridge.py"]
    );
    // Untouched keys keep their defaults.
    assert_eq!(config.metatrader.listen_addr, "127.0.0.1:9100");
}

#[test]
fn default_feed_must_exist() {
    let text = r#"
            default_feed = "ghost"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT"]
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid { .. }), "{err}");
}

#[test]
fn default_symbol_must_belong_to_default_feed() {
    let text = r#"
            default_feed = "binance"
            default_symbol = "DOGEUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT", "ETHUSDT"]
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid { .. }), "{err}");
}

#[test]
fn duplicate_feed_ids_are_rejected() {
    let text = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT"]
            [[feeds]]
            id = "binance"
            name = "Binance 2"
            provider = "binance"
            symbols = ["ETHUSDT"]
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid { .. }), "{err}");
}

#[test]
fn empty_feeds_are_rejected() {
    let text = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            feeds = []
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid { .. }), "{err}");
}

#[test]
fn unknown_provider_is_a_parse_error() {
    let text = r#"
            default_feed = "x"
            default_symbol = "Y"
            [[feeds]]
            id = "x"
            name = "X"
            provider = "kraken"
            symbols = ["Y"]
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Parse { .. }), "{err}");
}

/// The declared opening layout and bar spec are read from the feed entry,
/// in the same vocabulary `window menu > Workspace > Layout` and the BARS group speak.
#[test]
fn declared_layout_and_bars_are_read_and_resolved() {
    let text = r#"
            default_feed = "b"
            default_symbol = "AAA"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["AAA"]
            default_layout = "time+flow"
            default_bars = "time:5m"
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    assert_eq!(
        config.feeds[0].default_layout,
        Some(DeclaredLayout::TimeAndFlow)
    );
    assert_eq!(config.startup_spec_for("b"), Some(TIME.of(300_000)));
    assert_eq!(config.startup_spec_for("nope"), None);

    // Absent, both fields change nothing — the factory defaults stand,
    // exactly as before the fields existed.
    let (undeclared, _) = sample();
    assert_eq!(undeclared.feeds[0].default_layout, None);
    assert_eq!(undeclared.startup_spec_for("binance"), None);
}

/// The TOML names and [`DeclaredLayout::parse`] are one vocabulary: what
/// a config file may say, the `QUANTICK_LAYOUT` hook accepts, and
/// nothing else on either side.
#[test]
fn layout_names_agree_between_serde_and_parse() {
    for (name, expected) in [
        ("flow", DeclaredLayout::Flow),
        ("time", DeclaredLayout::Time),
        ("time+flow", DeclaredLayout::TimeAndFlow),
    ] {
        assert_eq!(DeclaredLayout::parse(name), Some(expected), "{name}");
        let toml = format!("layout = \"{name}\"");
        #[derive(Deserialize)]
        struct Probe {
            layout: DeclaredLayout,
        }
        let probe: Probe = toml::from_str(&toml).expect(name);
        assert_eq!(probe.layout, expected, "{name}");
    }
    assert_eq!(DeclaredLayout::parse("grid"), None);
    assert_eq!(DeclaredLayout::parse(" time "), Some(DeclaredLayout::Time));
}

/// A deal bar needs the venue's deal counter, and only a MetaTrader
/// session declares one: `trades:N` and `record_deals` are refused on
/// any other provider, naming the feed, and accepted on MetaTrader.
#[test]
fn trades_bars_and_deal_recording_are_metatrader_only() {
    let config = |provider: &str, key: &str| {
        format!(
            r#"
                default_feed = "f"
                default_symbol = "AAA"
                [[feeds]]
                id = "f"
                name = "F"
                provider = "{provider}"
                symbols = ["AAA"]
                {key}
            "#
        )
    };
    for key in [r#"default_bars = "trades:2000""#, "record_deals = true"] {
        // What a venue counts is its plugin's fact.
        let mut served = parse(
            &config("binance", key),
            ConfigSource::Embedded,
            &AddedSymbols::default(),
        )
        .expect("nothing is known of a feed before its plugin");
        served.register_installed_plugins(&shipped_plugins());
        let message = served.validate().expect_err(key).to_string();
        assert!(message.contains("'f'"), "the feed is named: {message}");
        assert!(
            message.contains("MetaTrader"),
            "the reason is named: {message}"
        );
        let ok = parse(
            &config("metatrader", key),
            ConfigSource::Embedded,
            &AddedSymbols::default(),
        )
        .unwrap_or_else(|error| panic!("{key} on MetaTrader: {error}"));
        let feed_asks = key.starts_with("record_deals");
        assert_eq!(ok.records_deals("f"), feed_asks);
        assert_eq!(ok.records_by_default(None, "f"), feed_asks);
        let saved = ok.records_by_default(Some(!feed_asks), "f");
        assert_eq!(saved, !feed_asks, "a saved choice outranks the feed");
        if key.starts_with("default_bars") {
            assert_eq!(ok.startup_spec_for("f"), Some(TRADES.of(2000)));
        }
    }
}

/// A `default_bars` no control could produce is refused at load, naming
/// the feed — its only runtime symptom would be a silently
/// factory-default chart.
#[test]
fn an_invalid_default_bars_is_refused_at_load() {
    for bad in [
        "time:0",
        "tick:0",
        "bananas:9",
        "time:5w",
        "time:13mo",
        "50",
    ] {
        let text = format!(
            r#"
                default_feed = "b"
                default_symbol = "AAA"
                [[feeds]]
                id = "b"
                name = "B"
                provider = "binance"
                symbols = ["AAA"]
                default_bars = "{bad}"
            "#
        );
        let err = parse(&text, ConfigSource::Embedded, &AddedSymbols::default()).expect_err(bad);
        let message = err.to_string();
        assert!(message.contains("default_bars"), "{message}");
        assert!(message.contains("'b'"), "the feed is named: {message}");
    }

    // An unknown layout name is a parse error, like an unknown provider.
    let text = r#"
            default_feed = "b"
            default_symbol = "AAA"
            [[feeds]]
            id = "b"
            name = "B"
            provider = "binance"
            symbols = ["AAA"]
            default_layout = "grid"
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap_err();
    assert!(matches!(err, ConfigError::Parse { .. }), "{err}");
}

/// The reach's shipped numbers and its defaults are one number each — a
/// file that says nothing must behave exactly like the constants the
/// module documents, or the two records start drifting the first time one
/// of them is tuned.
#[test]
fn an_absent_history_section_defaults_to_the_reach_constants() {
    let (config, _) = sample();
    let bounds = config.history.reach_bounds();
    assert_eq!(bounds.session_gap_ms, history_reach::SESSION_GAP_MS);
}

/// And a venue with different hours reaches the campaign through the file,
/// with no rebuild.
#[test]
fn a_configured_session_gap_and_lead_reach_the_campaign() {
    let text = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT"]
            [history]
            session_gap_minutes = 90
            previous_session_lead_minutes = 360
        "#;
    let config = parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap();
    let bounds = config.history.reach_bounds();
    assert_eq!(bounds.session_gap_ms, 90 * 60_000);
}

/// A gap of zero would make every print its own session, so the file is
/// refused rather than quietly repaired.
#[test]
fn a_session_gap_of_zero_is_refused() {
    let text = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT"]
            [history]
            session_gap_minutes = 0
        "#;
    let err = parse(text, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("a zero gap is not a configuration");
    assert!(
        format!("{err}").contains("session_gap_minutes"),
        "the message has to name the key: {err}"
    );
}

#[test]
fn plugin_feed_requires_valid_plugin_id_and_builtin_forbids_it() {
    let valid = r#"
            default_feed = "cedro"
            default_symbol = "WINZ26"
            [[feeds]]
            id = "cedro"
            name = "Cedro B3"
            provider = "plugin"
            plugin_id = "cedro-b3"
            symbols = ["WINZ26"]
        "#;
    let cfg = parse(valid, ConfigSource::Embedded, &AddedSymbols::default())
        .expect("valid plugin feed parses");
    assert_eq!(cfg.feeds[0].provider, "cedro-b3");

    let missing_id = r#"
            default_feed = "cedro"
            default_symbol = "WINZ26"
            [[feeds]]
            id = "cedro"
            name = "Cedro B3"
            provider = "plugin"
            symbols = ["WINZ26"]
        "#;
    let err = parse(missing_id, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("plugin feed without plugin_id is refused");
    assert!(format!("{err}").contains("plugin_id"), "{err}");

    let bad_id = r#"
            default_feed = "cedro"
            default_symbol = "WINZ26"
            [[feeds]]
            id = "cedro"
            name = "Cedro B3"
            provider = "plugin"
            plugin_id = "Bad_ID"
            symbols = ["WINZ26"]
        "#;
    let err = parse(bad_id, ConfigSource::Embedded, &AddedSymbols::default())
        .expect_err("plugin feed with invalid plugin_id is refused");
    assert!(format!("{err}").contains("plugin_id"), "{err}");

    let unexpected_id = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            plugin_id = "cedro-b3"
            symbols = ["BTCUSDT"]
        "#;
    let err = parse(
        unexpected_id,
        ConfigSource::Embedded,
        &AddedSymbols::default(),
    )
    .expect_err("builtin feed with plugin_id is refused");
    assert!(format!("{err}").contains("plugin_id"), "{err}");
}

/// A minimal valid config for lookups in tests.
fn sample() -> (AppConfig, ConfigSource) {
    let text = r#"
            default_feed = "binance"
            default_symbol = "BTCUSDT"
            [[feeds]]
            id = "binance"
            name = "Binance"
            provider = "binance"
            symbols = ["BTCUSDT", "ETHUSDT"]
        "#;
    (
        parse(text, ConfigSource::Embedded, &AddedSymbols::default()).unwrap(),
        ConfigSource::Embedded,
    )
}
