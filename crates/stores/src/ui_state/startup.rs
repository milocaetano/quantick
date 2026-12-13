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
    #[allow(clippy::expect_used, reason = "default_feed is validated to exist")]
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
            #[allow(clippy::expect_used, reason = "default_feed is validated to exist")]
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
#[path = "startup_tests.rs"]
mod startup_tests;
