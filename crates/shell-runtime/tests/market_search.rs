//! How the replay page's market field names its sources. A process of its
//! own: the installed plugins are global.

use quantick_feed::plugin::configure_installed_plugins;
use quantick_shell_runtime::market_search::replay_sources;
use quantick_sources::plugin::PluginManifest;
use quantick_stores::config::AppConfig;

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

    let sources = replay_sources(&config, "");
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
