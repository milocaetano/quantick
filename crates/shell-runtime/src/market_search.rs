//! The market palette's search beyond the config: which plugins to ask, and
//! what their answers are on this window's feeds. The replay page's market
//! field asks the same, by source.

use quantick_feed::plugin::replay_provider;
use quantick_feed::plugin_search::{self, AskState, PluginReply, SearchPlugin};
use quantick_stores::config::AppConfig;
use quantick_stores::plugins::PluginRegistry;
use quantick_stores::symbols_file::AddedSymbols;
use quantick_workspace::market_list::{
    COMMAND_PREFIX, FoundMarket, MarketSnapshot, SearchAnswer, SearchExtras, SearchState,
};

/// What the plugins say of `query`, on the feeds `config` lists. `by_call` asks
/// at once; the palette asks once typing pauses. Never waits.
pub fn extras(config: &AppConfig, this_feed: &str, query: &str, by_call: bool) -> SearchExtras {
    let mut plugins: Vec<SearchPlugin> = Vec::new();
    for feed in &config.feeds {
        if let Some(plugin) = quantick_feed::plugin::installed(&feed.id)
            && !plugins.iter().any(|(known, _)| known.id == plugin.0.id)
        {
            plugins.push(plugin);
        }
    }
    let query = query.trim();
    let query = if query.starts_with(COMMAND_PREFIX) {
        ""
    } else {
        query
    };
    let replies = if by_call {
        plugin_search::call(query, &plugins, is_on)
    } else {
        plugin_search::poll(query, &plugins, is_on)
    };
    let answers = replies
        .into_iter()
        .filter_map(|reply| answer(config, &plugins, reply));
    SearchExtras {
        this_feed: this_feed.to_owned(),
        opened: Vec::new(),
        answers: answers.collect(),
    }
}

/// What the replay page's market field is told: the sources that download
/// days, their markets and what the plugins say of `query`, each keyed by
/// provider rather than by feed.
/// With no `query` the plugins are not asked anything.
pub fn replay_sources(config: &AppConfig, query: Option<&str>) -> MarketSnapshot {
    let (venues, markets) = config.market_catalog(&AddedSymbols::default());
    let source = |feed: &str| {
        let provider = config.provider_of(feed);
        let downloads = provider.filter(|provider| replay_provider(provider).0);
        downloads.map(str::to_owned)
    };
    let mut sources = MarketSnapshot {
        extras: query.map_or(SearchExtras::NONE, |query| extras(config, "", query, false)),
        ..MarketSnapshot::default()
    };
    for mut venue in venues {
        if let Some(provider) = source(&venue.feed_id)
            && !sources.venues.iter().any(|held| held.feed_id == provider)
        {
            // Several feeds of one provider are one source, which none of
            // their names fits. A lone feed's name tells it from the other
            // providers of its plugin.
            let feeds = config.feeds.iter();
            if feeds
                .filter(|feed| feed.provider == provider)
                .nth(1)
                .is_some()
            {
                venue.name = replay_provider(&provider).1;
            }
            venue.feed_id = provider;
            sources.venues.push(venue);
        }
    }
    sources.markets = markets
        .into_iter()
        .filter_map(|mut market| {
            market.feed_id = source(&market.feed_id)?;
            Some(market)
        })
        .collect();
    for answer in &mut sources.extras.answers {
        answer.markets.retain_mut(|found| {
            source(&found.feed_id).is_some_and(|provider| {
                found.feed_id = provider;
                true
            })
        });
    }
    sources
}

/// Whether the plugin `id` is switched on now, as its switch is saved.
fn is_on(id: &str) -> bool {
    let root = quantick_stores::plugins::root();
    root.is_none_or(|root| PluginRegistry::discover(root).is_on(id))
}

/// A reply in the list's words, each market on the feed of its plugin that
/// takes the symbol; a market no listed feed takes is left out.
fn answer(
    config: &AppConfig,
    plugins: &[SearchPlugin],
    reply: PluginReply,
) -> Option<SearchAnswer> {
    let state = match reply.state {
        AskState::Off => return None,
        AskState::Searching => SearchState::Searching,
        AskState::NoAnswer => SearchState::NoAnswer,
        AskState::Answered => SearchState::Answered,
        AskState::Failed(why) => SearchState::Failed(why),
        AskState::NotRunning => SearchState::NotRunning,
    };
    let (manifest, _) = plugins.iter().find(|(one, _)| one.id == reply.plugin_id)?;
    let feeds: Vec<&str> = (config.feeds.iter())
        .map(|feed| feed.id.as_str())
        .filter(|id| manifest.answers(id))
        .collect();
    let markets = (reply.symbols.into_iter()).filter_map(|one| {
        let takes = |id: &&&str| manifest.refused_symbol(id, &one.symbol).is_none();
        let feed_id = (*feeds.iter().find(takes)?).to_owned();
        let described = [one.description, one.exchange].into_iter().flatten();
        Some(FoundMarket {
            feed_id,
            description: described.collect::<Vec<_>>().join(" \u{b7} "),
            symbol: one.symbol,
        })
    });
    Some(SearchAnswer {
        plugin: reply.name,
        state,
        markets: markets.collect(),
    })
}
