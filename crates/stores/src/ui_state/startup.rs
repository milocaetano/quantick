//! What the window opens on: the saved cockpit filtered against the config,
//! an explicitly requested launch market reconciled with it, and the market
//! and bar spec the first tab streams before the window exists.
use super::{SavedTab, Workspace};
use crate::config::{AppConfig, DeclaredLayout, ProviderKind};
use quantick_chart::state::BarConfiguration;

/// The market and spec the window's first feed is spawned on, beside the
/// workspace the window then restores.
#[derive(Debug)]
pub struct Opening {
    pub workspace: Workspace,
    pub feed: String,
    pub symbol: String,
    pub provider: ProviderKind,
    pub spec: BarConfiguration,
}

/// Decide the opening from the `saved` workspace: an env-named market
/// (`env_chose_market`, already applied to `config`) wins, else the saved first
/// tab's market, which `config` then names too. The spec is the first tab's
/// own rule, else the feed's `default_bars`, else the factory spec: the
/// workspace is the user's own answer, `default_bars` only a suggestion.
///
/// # Panics
/// When `config`'s default feed is unknown; config validation refuses that.
#[must_use]
pub fn plan_opening(
    saved: Workspace,
    config: &mut AppConfig,
    env_chose_market: bool,
    clamp_split: fn(f32) -> f32,
) -> Opening {
    let restored = super::restore(saved, config, clamp_split);
    let workspace = reconcile_startup(restored, config, env_chose_market);
    if !env_chose_market && let Some((feed, symbol)) = workspace.first_market() {
        config.default_feed = feed.to_owned();
        config.default_symbol = symbol.to_owned();
    }
    let feed = config.default_feed.clone();
    #[allow(
        clippy::expect_used,
        reason = "config validation guarantees default_feed names a configured feed"
    )]
    let provider = config
        .provider_of(&feed)
        .expect("default_feed validated to exist");
    let spec = workspace
        .tabs
        .first()
        .and_then(flow_spec)
        .unwrap_or_else(|| config.opening_spec_for(&feed));
    Opening {
        symbol: config.default_symbol.clone(),
        feed,
        provider,
        spec,
        workspace,
    }
}

/// The bar rule a saved tab's flow pane was last read on, if it still parses.
#[must_use]
pub fn flow_spec(saved: &SavedTab) -> Option<BarConfiguration> {
    quantick_engine::bar_registry::BUILTIN_BARS
        .parse(&saved.flow_bars)
        .ok()
}

/// The first document is adopted by the already-streaming startup tab. Move a
/// matching saved tab there intact, or add the new market with feed defaults.
/// Other tabs and installation settings survive; implicit startup is unchanged.
#[must_use]
fn reconcile_startup(mut workspace: Workspace, config: &AppConfig, explicit: bool) -> Workspace {
    if !explicit {
        return workspace;
    }
    let selected = workspace
        .tabs
        .iter()
        .position(|tab| tab.feed == config.default_feed && tab.symbol == config.default_symbol);
    let tab = selected.map_or_else(
        || {
            #[allow(
                clippy::expect_used,
                reason = "config validation guarantees default_feed names a configured feed"
            )]
            let feed = config
                .feed(&config.default_feed)
                .expect("validated startup feed");
            SavedTab::new(
                config.default_feed.clone(),
                config.default_symbol.clone(),
                feed.default_layout.unwrap_or(DeclaredLayout::Flow),
                feed.default_bars
                    .clone()
                    .unwrap_or_else(|| crate::config::factory_flow_spec().to_config_string()),
            )
        },
        |index| workspace.tabs.remove(index),
    );
    workspace.tabs.insert(0, tab);
    workspace.active_tab = 0;
    workspace
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AppConfig {
        let mut config: AppConfig = toml::from_str(crate::config::EMBEDDED_DEFAULT).unwrap();
        config.default_feed = "binance-futures".to_owned();
        config.default_symbol = "BTCUSDT.p".to_owned();
        config
    }

    fn tab(feed: &str, symbol: &str) -> SavedTab {
        toml::from_str(&format!("feed = '{feed}'\nsymbol = '{symbol}'\nlayout = 'time+flow'\nflow_bars = 'tick:123'\nsplit_fraction = 0.31\ncontext_bars = ['time:5m', 'time:1h']\ncontext_layouts = [7, 9]\nflow_layout = 11\n")).unwrap()
    }

    #[test]
    fn explicit_matching_market_preserves_custom_panes_and_looks() {
        let spot = tab("binance", "BTCUSDT");
        let futures = tab("binance-futures", "BTCUSDT.p");
        let workspace = Workspace::new(
            false,
            Some([900.0, 600.0]),
            0,
            vec![spot.clone(), futures.clone()],
            None,
        );
        let restored = reconcile_startup(workspace, &config(), true);
        assert_eq!(restored.tabs, vec![futures, spot]);
        assert_eq!(restored.active_tab, 0);
        assert!(!restored.save_on_exit);
        assert_eq!(restored.window, Some([900.0, 600.0]));
    }

    #[test]
    fn explicit_new_market_keeps_other_tabs_and_implicit_startup_is_identical() {
        let spot = tab("binance", "BTCUSDT");
        let workspace = Workspace::new(true, None, 0, vec![spot.clone()], None);
        assert_eq!(
            reconcile_startup(workspace.clone(), &config(), false),
            workspace
        );
        let restored = reconcile_startup(workspace, &config(), true);
        assert_eq!(
            restored.first_market(),
            Some(("binance-futures", "BTCUSDT.p"))
        );
        assert_eq!(restored.tabs[1], spot);
        assert_eq!(restored.active_tab, 0);
    }

    /// The opening order, one row per rung: an env-named market, then the
    /// saved first tab, then the feed's `default_bars`, then the factory spec.
    #[test]
    fn the_opening_follows_env_then_saved_then_feed_default_then_factory() {
        let bars = |text: &str| {
            quantick_engine::bar_registry::BUILTIN_BARS
                .parse(text)
                .unwrap()
        };
        let ethusdt = Some(("binance", "ETHUSDT", "tick:123"));
        let configured = ("binance-futures", "BTCUSDT.p");
        // (row, env named the market, saved first tab, every feed's
        // default_bars, opening market, opening spec)
        let rows = [
            (
                "the saved first tab decides",
                false,
                ethusdt,
                Some("tick:77"),
                ("binance", "ETHUSDT"),
                bars("tick:123"),
            ),
            (
                "an env market beats the saved one",
                true,
                ethusdt,
                Some("tick:77"),
                configured,
                bars("tick:77"),
            ),
            (
                "an env market keeps its saved spec",
                true,
                Some(("binance-futures", "BTCUSDT.p", "tick:123")),
                Some("tick:77"),
                configured,
                bars("tick:123"),
            ),
            (
                "no saved tab opens the feed default",
                false,
                None,
                Some("tick:77"),
                configured,
                bars("tick:77"),
            ),
            (
                "an unreadable saved tab is dropped",
                false,
                Some(("binance", "ETHUSDT", "no-such-bars")),
                Some("tick:77"),
                configured,
                bars("tick:77"),
            ),
            (
                "a feed with no default opens the factory spec",
                false,
                None,
                None,
                configured,
                crate::config::factory_flow_spec(),
            ),
        ];
        for (row, explicit, saved, feed_default, market, spec) in rows {
            let mut config = config();
            for feed in &mut config.feeds {
                feed.default_bars = feed_default.map(str::to_owned);
            }
            let tabs = saved
                .map(|(feed, symbol, bars)| SavedTab::new(feed, symbol, DeclaredLayout::Flow, bars))
                .into_iter()
                .collect();
            let saved = Workspace::new(true, None, 0, tabs, None);
            let opening = plan_opening(saved, &mut config, explicit, |fraction| fraction);
            let opened = (opening.feed.as_str(), opening.symbol.as_str());
            assert_eq!(opened, market, "{row}: market");
            let default = (config.default_feed.as_str(), config.default_symbol.as_str());
            assert_eq!(default, market, "{row}: the config follows the opening");
            assert_eq!(
                Some(opening.provider),
                config.provider_of(market.0),
                "{row}: provider"
            );
            assert_eq!(opening.spec, spec, "{row}: spec");
        }
    }

    /// Review #25: the factory spec has one owner, the one boot falls back
    /// to, so a feed with no `default_bars` opens on it here too.
    #[test]
    fn a_feed_without_default_bars_opens_on_the_factory_spec_boot_uses() {
        let mut config = config();
        for feed in &mut config.feeds {
            feed.default_bars = None;
        }
        let workspace = Workspace::new(true, None, 0, Vec::new(), None);
        let restored = reconcile_startup(workspace, &config, true);
        assert_eq!(
            restored.tabs[0].flow_bars,
            crate::config::factory_flow_spec().to_config_string()
        );
        assert_eq!(
            config.opening_spec_for(&config.default_feed),
            crate::config::factory_flow_spec()
        );
    }
}
