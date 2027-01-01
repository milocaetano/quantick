//! The market palette's search beyond the config: which plugins to ask, and
//! what their answers are on this window's feeds.

use quantick_feed::plugin_search::{self, AskState, PluginReply, SearchPlugin};
use quantick_stores::config::AppConfig;
use quantick_stores::plugins::PluginRegistry;
use quantick_workspace::market_list::{
    COMMAND_PREFIX, FoundMarket, SearchAnswer, SearchExtras, SearchState,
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
