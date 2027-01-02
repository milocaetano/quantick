//! What the list is told past the config: the active tab's feed, the markets
//! opened lately, what each plugin says of the text typed, and the rows and
//! headings that make of it.

use super::rows::{MarketGroup, MarketRow, MarketStatus, add_row, group};
use super::world::{MarketWorld, VenueKind, find_market};

/// The most answers of one plugin listed; more are asked for by typing more.
pub const MAX_FOUND_ROWS: usize = 50;

/// The most answers of each plugin listed when several are asked, so that one
/// does not push another out of view.
pub const SHARED_FOUND_ROWS: usize = 8;

/// See the module docs. Empty, the list is the config's alone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchExtras {
    /// The active tab's feed, whose markets a search lists early.
    pub this_feed: String,
    /// `(feed, symbol)` of the markets opened lately, newest first.
    pub opened: Vec<(String, String)>,
    pub answers: Vec<SearchAnswer>,
}

impl SearchExtras {
    /// No search: the config's list alone.
    pub const NONE: Self = Self {
        this_feed: String::new(),
        opened: Vec::new(),
        answers: Vec::new(),
    };
}

/// Where one plugin stands on the text typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchState {
    Searching,
    NoAnswer,
    Answered,
    Failed(String),
    NotRunning,
}

/// One plugin's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchAnswer {
    /// The plugin's name.
    pub plugin: String,
    pub state: SearchState,
    pub markets: Vec<FoundMarket>,
}

/// One market a plugin answered with, on the feed that takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMarket {
    pub feed_id: String,
    pub symbol: String,
    pub description: String,
}

impl SearchState {
    /// The heading of this plugin's group, `shown` of `found` markets new to
    /// the list, at most `cap` of them listed.
    fn heading(&self, plugin: &str, found: usize, shown: usize, cap: usize) -> String {
        let cut = if shown > cap {
            format!(" \u{b7} first {cap}, type more")
        } else {
            String::new()
        };
        match self {
            Self::Searching => format!("Searching {plugin}\u{2026}"),
            Self::NoAnswer => format!("{plugin}: no answer after 10 s"),
            Self::Failed(why) => format!("{plugin}: {why}"),
            Self::NotRunning if found == 0 => {
                format!("{plugin} is not running: the config's list only")
            }
            Self::NotRunning => format!("{plugin} is not running: its last answer{cut}"),
            Self::Answered if found == 0 => format!("Nothing on {plugin}"),
            Self::Answered if shown == 0 => format!("Nothing more on {plugin}"),
            Self::Answered => format!("{plugin}{cut}"),
        }
    }
}

/// One group a plugin, of the markets the config does not already list; those
/// with only their status line first.
pub(super) fn answer_groups(world: &MarketWorld<'_>) -> Vec<MarketGroup> {
    let cap = match world.extras.answers.len() {
        0 | 1 => MAX_FOUND_ROWS,
        _ => SHARED_FOUND_ROWS,
    };
    let mut groups: Vec<MarketGroup> = (world.extras.answers.iter())
        .map(|answer| {
            let new = (answer.markets.iter())
                .filter(|found| find_market(world, &found.feed_id, &found.symbol).is_none())
                .filter_map(|found| found_row(world, found));
            let mut rows: Vec<MarketRow> = new.collect();
            let found = answer.markets.len();
            let heading = (answer.state).heading(&answer.plugin, found, rows.len(), cap);
            rows.truncate(cap);
            group(&heading, rows)
        })
        .collect();
    groups.sort_by_key(|group| !group.rows.is_empty());
    groups
}

/// A row that adds `found` to its venue and opens it.
fn found_row(world: &MarketWorld<'_>, found: &FoundMarket) -> Option<MarketRow> {
    let venue = (world.venues.iter())
        .find(|venue| venue.feed_id == found.feed_id && venue.kind == VenueKind::Live)?;
    let mut row = add_row(venue, &found.symbol);
    row.status = MarketStatus::Found(found.description.clone());
    Some(row)
}
