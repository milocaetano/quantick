//! How the replay page's market field names its sources. A process of its
//! own: the installed plugins are global.

use quantick_feed::plugin::{configure_installed_plugins, taken_symbol};
use quantick_feed::replay_desk::{GetDataPanel, Phase};
use quantick_shell_runtime::market_search::replay_sources;
use quantick_sources::plugin::PluginManifest;
use quantick_stores::config::AppConfig;
use quantick_ui_model::replay_browser::{State, market_list};

#[test]
fn a_source_takes_its_plugins_name_only_when_several_feeds_share_it() {
    let manifests = [
        include_str!("../../../plugins/binance/plugin.toml"),
        include_str!("../../../plugins/metatrader/plugin.toml"),
    ];
    configure_installed_plugins(manifests.map(|text| {
        let manifest: PluginManifest = toml::from_str(text).expect("a shipped manifest");
        (manifest, std::path::PathBuf::new())
    }));
    let feed = |id: &str, name: &str, provider: &str| {
        format!(
            "[[feeds]]\nid = \"{id}\"\nname = \"{name}\"\nprovider = \"{provider}\"\n\
             symbols = [\"ABC\"]\n"
        )
    };
    let config: AppConfig = toml::from_str(
        &[
            "default_feed = \"binance\"\ndefault_symbol = \"ABC\"\n".to_owned(),
            feed("binance", "Binance", "binance"),
            feed(
                "binance-futures",
                "Binance USD-M perpetual",
                "binance-futures",
            ),
            feed("tickmill", "MetaTrader - Tickmill", "metatrader5"),
            feed("b3", "MetaTrader - B3", "metatrader5"),
        ]
        .concat(),
    )
    .expect("feeds");

    let sources = replay_sources(&config, Some(""));
    let named: Vec<(&str, &str)> = sources
        .venues
        .iter()
        .map(|venue| (venue.feed_id.as_str(), venue.name.as_str()))
        .collect();

    assert_eq!(
        named,
        [
            // One plugin, two providers: only the feeds' names tell them apart.
            ("binance", "Binance"),
            ("binance-futures", "Binance USD-M perpetual"),
            // Two feeds of one provider: neither feed's name is the source's.
            ("metatrader5", "MetaTrader 5"),
        ]
    );
}

/// One plugin, spot and futures: it picks the market by the symbol, so a
/// symbol asked of the other provider would file days under the wrong one.
#[test]
fn a_symbol_is_asked_only_of_a_source_that_takes_it() {
    let text = include_str!("../../../plugins/binance/plugin.toml");
    let metatrader = include_str!("../../../plugins/metatrader/plugin.toml");
    configure_installed_plugins([text, metatrader].map(|text| {
        let manifest: PluginManifest = toml::from_str(text).expect("a shipped manifest");
        (manifest, std::path::PathBuf::new())
    }));
    let config: AppConfig = toml::from_str(
        "default_feed = \"binance\"\ndefault_symbol = \"BTCUSDT\"\n\
         [[feeds]]\nid = \"binance\"\nname = \"Binance\"\nprovider = \"binance\"\n\
         symbols = [\"BTCUSDT\"]\n\
         [[feeds]]\nid = \"binance-futures\"\nname = \"Binance USD-M perpetual\"\n\
         provider = \"binance-futures\"\nsymbols = [\"BTCUSDT.p\"]\n",
    )
    .expect("feeds");

    for (typed, expected) in [
        ("SOLUSDT", &["binance SOLUSDT"][..]),
        ("SOLUSDT.p", &["binance-futures SOLUSDT.p"][..]),
        ("solusdt.P", &["binance-futures SOLUSDT.p"][..]),
    ] {
        let sources = replay_sources(&config, Some(typed));
        let state = State::default();
        let listing = market_list(
            &state,
            &sources,
            str::to_owned,
            typed,
            |_| true,
            taken_symbol,
        );
        let asked: Vec<String> = listing
            .rows()
            .map(|row| format!("{} {}", row.feed_id, row.symbol))
            .collect();
        assert_eq!(asked, expected, "{typed}");
    }

    // The look-up itself refuses it, whoever asked: nothing is started.
    for (provider, symbol) in [("binance-futures", "SOLUSDT"), ("binance", "SOLUSDT.p")] {
        let mut panel = GetDataPanel::new();
        panel.lookup = Box::new(|_| panic!("a refused symbol asked its source"));
        panel.choose(provider, symbol, None);
        panel.probe("replay");
        assert!(
            matches!(panel.phase, Phase::Failed { .. }),
            "{provider} {symbol}"
        );
    }
}
