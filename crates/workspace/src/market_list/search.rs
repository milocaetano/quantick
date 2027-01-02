//! Finding markets: the list for a query, the browse an empty query shows,
//! the filter every row answers, the tab Enter focuses and the tab that
//! keeps a market in its venue's list.

use super::copy::{
    COMMAND_PREFIX, COMMANDS_GROUP, MARKETS_GROUP, RECENT_CLOSED_LIMIT, RECENT_GROUP,
    START_HERE_GROUP, as_typed_heading, no_match_heading,
};

use super::found::answer_groups;
use super::rows::{
    MarketGroup, MarketListing, MarketRow, MarketStatus, add_row, catalog_row, group, replay_row,
};
use super::world::{MarketWorld, OpenMarket, VenueKind, find_market};

/// The bar a market remembers: its first open tab's, else the one its tab
/// last closed on, else its venue's `default_bars`. `None` when it has none
/// (a new tab then takes the active tab's) or the config does not offer it.
#[must_use]
pub fn market_bar(world: &MarketWorld<'_>, feed_id: &str, symbol: &str) -> Option<String> {
    let market = find_market(world, feed_id, symbol)?;
    catalog_row(world, market)?.bar
}

/// The pane timeframes a market remembers, as [`market_bar`] remembers its
/// flow bar: its first open tab's context charts, else the ones its tab last
/// closed on. Empty when it has none: a new tab then opens as any new tab does.
#[must_use]
pub fn market_context_bars(world: &MarketWorld<'_>, feed_id: &str, symbol: &str) -> Vec<String> {
    let market = find_market(world, feed_id, symbol);
    let row = market.and_then(|market| catalog_row(world, market));
    row.map(|row| row.context_bars).unwrap_or_default()
}

/// Build the list for `query`.
#[must_use]
pub fn list_markets(world: &MarketWorld<'_>, query: &str) -> MarketListing {
    MarketListing {
        groups: list_groups(world, query.trim()),
        inherited_bar: world.inherited_bar.map(str::to_owned),
    }
}

fn list_groups(world: &MarketWorld<'_>, query: &str) -> Vec<MarketGroup> {
    if query.starts_with(COMMAND_PREFIX) {
        return vec![group(COMMANDS_GROUP, Vec::new())];
    }
    if query.is_empty() {
        return browse(world);
    }
    let needle = query.to_lowercase();
    let mut found: Vec<MarketRow> = world
        .markets
        .iter()
        .filter_map(|market| catalog_row(world, market))
        .chain(replay_rows(world))
        .filter(|row| row_matches(world, row, &needle))
        .collect();
    let answers = answer_groups(world);
    if found.is_empty() {
        let adds = world
            .venues
            .iter()
            .filter(|venue| venue.kind == VenueKind::Live)
            .map(|venue| {
                let mut row = add_row(venue, query);
                // Named rather than left out, and never chosen.
                if let Some(missing) = &venue.missing {
                    row.status = MarketStatus::Unserved(missing.why.label());
                    row.missing = Some(missing.clone());
                    row.hover = Some(missing.advice());
                }
                row
            })
            .collect();
        // What the venues answered comes before adding the text blind.
        let heading = if answers.iter().any(|answer| !answer.rows.is_empty()) {
            as_typed_heading(query)
        } else {
            no_match_heading(query)
        };
        let mut groups = answers;
        groups.push(group(&heading, adds));
        return groups;
    }
    let mut assets: Vec<String> = Vec::new();
    for row in &found {
        if !assets.contains(&row.asset) {
            assets.push(row.asset.clone());
        }
    }
    found.sort_by_key(|row| assets.iter().position(|asset| asset == &row.asset));
    if !world.extras.this_feed.is_empty() {
        found.sort_by_key(|row| nearness(world, row));
    }
    let mut groups = vec![group(MARKETS_GROUP, found)];
    groups.extend(answers);
    groups
}

/// A search lists open and recent markets first, then this feed's.
fn nearness(world: &MarketWorld<'_>, row: &MarketRow) -> u8 {
    let lately = !row.tabs.is_empty()
        || matches!(row.status, MarketStatus::Closed(_))
        || (world.extras.opened.iter())
            .any(|(feed, symbol)| (feed, symbol) == (&row.feed_id, &row.symbol));
    match (lately, row.feed_id == world.extras.this_feed) {
        (true, _) => 0,
        (false, true) => 1,
        (false, false) => 2,
    }
}

/// The tab Enter focuses for this market at this bar and workspace, if one
/// already shows exactly that. The palette's label and `market.open` both
/// ask this.
#[must_use]
pub fn focus_target<'a>(
    open: &'a [OpenMarket],
    feed_id: &str,
    symbol: &str,
    bar: &str,
    workspace: &str,
) -> Option<&'a OpenMarket> {
    open.iter().find(|tab| {
        !tab.replay
            && tab.feed_id == feed_id
            && tab.symbol == symbol
            && tab.workspace == workspace
            && tab.bar == bar
    })
}

/// Why a live tab keeps `symbol` of feed `feed_id` in its list, or `None`
/// when none shows it. The palette's own removal rule; whether the catalog
/// lets the symbol go is `SymbolCatalog::check_remove`'s (stores).
#[must_use]
pub fn tab_refusal(open: &[OpenMarket], feed_id: &str, symbol: &str) -> Option<String> {
    let shown =
        (open.iter()).any(|tab| !tab.replay && tab.feed_id == feed_id && tab.symbol == symbol);
    shown.then(|| format!("A tab is showing {symbol} \u{2014} close it first"))
}

/// Whether a row answers `needle` (lower-cased): its symbol, venue or asset,
/// or one of its asset's aliases. Every row the query filters asks this.
pub(super) fn row_matches(world: &MarketWorld<'_>, row: &MarketRow, needle: &str) -> bool {
    [&row.symbol, &row.venue, &row.asset]
        .into_iter()
        .any(|text| text.to_lowercase().contains(needle))
        || alias_hit(world, &row.asset, needle)
}

fn alias_hit(world: &MarketWorld<'_>, asset: &str, needle: &str) -> bool {
    world.markets.iter().any(|market| {
        market.asset == asset
            && market
                .aliases
                .iter()
                .any(|alias| alias.to_lowercase().contains(needle))
    })
}

/// The empty query: Recent (or Start here), then one group per venue of
/// what is left.
fn browse(world: &MarketWorld<'_>) -> Vec<MarketGroup> {
    let mut groups = Vec::new();
    let mut recent: Vec<MarketRow> = Vec::new();
    let push = |rows: &mut Vec<MarketRow>, row: MarketRow| {
        if !rows.iter().any(|seen| same_row(seen, &row)) {
            rows.push(row);
        }
    };
    let mut open: Vec<&OpenMarket> = world.open.iter().collect();
    open.sort_by_key(|tab| tab.position);
    for tab in open {
        let row = if tab.replay {
            Some(replay_row(tab))
        } else {
            find_market(world, &tab.feed_id, &tab.symbol)
                .and_then(|market| catalog_row(world, market))
        };
        if let Some(row) = row {
            push(&mut recent, row);
        }
    }
    for closed in world.recent.entries() {
        if let Some(row) = find_market(world, &closed.feed_id, &closed.symbol)
            .and_then(|market| catalog_row(world, market))
        {
            push(&mut recent, row);
        }
    }
    // Markets opened in an earlier run, after this run's own.
    for (feed, symbol) in &world.extras.opened {
        if recent.len() >= RECENT_CLOSED_LIMIT {
            break;
        }
        if let Some(row) =
            find_market(world, feed, symbol).and_then(|market| catalog_row(world, market))
        {
            push(&mut recent, row);
        }
    }
    let mut shown = recent.clone();
    if recent.is_empty() {
        let starters: Vec<MarketRow> = world
            .markets
            .iter()
            .filter(|market| market.feed_id == world.starter_feed)
            .filter_map(|market| catalog_row(world, market))
            .collect();
        shown.extend(starters.iter().cloned());
        if !starters.is_empty() {
            groups.push(group(START_HERE_GROUP, starters));
        }
    } else {
        groups.push(group(RECENT_GROUP, recent));
    }
    for venue in world.venues {
        let rows: Vec<MarketRow> = world
            .markets
            .iter()
            .filter(|market| market.feed_id == venue.feed_id)
            .filter_map(|market| catalog_row(world, market))
            .filter(|row| !shown.iter().any(|seen| same_row(seen, row)))
            .collect();
        if !rows.is_empty() {
            groups.push(group(&venue.name, rows));
        }
    }
    groups
}

fn same_row(one: &MarketRow, other: &MarketRow) -> bool {
    (&one.feed_id, &one.symbol, one.kind) == (&other.feed_id, &other.symbol, other.kind)
}

fn replay_rows<'a>(world: &'a MarketWorld<'a>) -> impl Iterator<Item = MarketRow> + 'a {
    world.open.iter().filter(|tab| tab.replay).map(replay_row)
}
