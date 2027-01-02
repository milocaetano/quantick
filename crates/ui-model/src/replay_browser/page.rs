//! What the drawer's replay page decides for itself: when to ask a source for
//! a market's days, and which saved days it lists.

use std::collections::BTreeSet;

use quantick_workspace::market_list::{MarketListing, MarketRow, MarketStatus, no_match_heading};

/// The page's line over text no market matches.
pub const NO_SOURCE_LISTS: &str = "No configured source lists this market.";

use super::SavedDay;

/// What is known of the page's market as a pass starts.
#[derive(Debug, Clone, Copy)]
pub struct LookUpFacts<'a> {
    pub provider: &'a str,
    pub symbol: &'a str,
    /// The page may ask now: its source serves days, nothing is being typed,
    /// and no job or failure stands.
    pub may_ask: bool,
    /// A question is out.
    pub asking: bool,
    /// The source answered for this market.
    pub answered: bool,
}

/// `(provider, symbol)`.
type Market = (String, String);

/// When the page asks a source by itself: as a market is chosen, and never
/// again for a market whose question failed or was cancelled.
#[derive(Debug, Default)]
pub struct AutoLookUp {
    /// The market of the question last put.
    put: Option<Market>,
    unanswered: BTreeSet<Market>,
}

impl AutoLookUp {
    /// A question was put for this market, by the page or by the user.
    pub fn asked(&mut self, provider: &str, symbol: &str) {
        let market = (provider.to_owned(), symbol.to_owned());
        self.unanswered.remove(&market);
        self.put = Some(market);
    }

    /// The page stopped its own question, which is no answer.
    pub fn withdrawn(&mut self) {
        self.put = None;
    }

    /// Whether to ask now.
    pub fn step(&mut self, facts: LookUpFacts<'_>) -> bool {
        let same = |market: &Market| market.0 == facts.provider && market.1 == facts.symbol;
        // A question left for another market says nothing of either.
        if self.put.as_ref().is_some_and(|put| !same(put)) {
            self.put = None;
        }
        if !facts.asking
            && let Some(put) = self.put.take()
            && !facts.answered
        {
            self.unanswered.insert(put);
        }
        let ask = facts.may_ask
            && !facts.asking
            && !facts.answered
            && !facts.symbol.is_empty()
            && !self.unanswered.iter().any(same);
        if ask {
            self.asked(facts.provider, facts.symbol);
        }
        ask
    }
}

/// An Enter that outran the sources' search waits for their answer, so that a
/// market they list is taken rather than the text as typed.
#[derive(Debug, Default)]
pub struct HeldEnter(Option<String>);

impl HeldEnter {
    /// The field was left: nothing waits.
    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// One pass: Enter pressed or not, on `query`; whether the selected row is
    /// a listed market; whether a search is out. Whether to pick now.
    pub fn step(&mut self, entered: bool, query: &str, listed: bool, searching: bool) -> bool {
        if entered {
            self.0 = Some(query.to_owned());
        }
        if self.0.as_deref() != Some(query) {
            self.0 = None;
            return false;
        }
        let take = listed || !searching;
        if take {
            self.0 = None;
        }
        take
    }
}

/// Whether the row asks a source for the text as typed.
#[must_use]
pub fn is_ask(row: &MarketRow) -> bool {
    matches!(row.status, MarketStatus::Ask(_))
}

/// While a search is out, nothing has yet failed to match.
pub fn while_searching(listing: &mut MarketListing, query: &str) {
    let unmatched = [NO_SOURCE_LISTS.to_owned(), no_match_heading(query.trim())];
    listing
        .groups
        .retain(|group| !group.rows.is_empty() || !unmatched.contains(&group.heading));
    for group in &mut listing.groups {
        if unmatched.contains(&group.heading) {
            group.heading = format!("Or ask for \u{201c}{}\u{201d}", query.trim());
        }
    }
}

/// The saved days the page lists.
#[derive(Debug)]
pub struct SavedList<'a> {
    /// The rows are the page's market's alone.
    pub of_asset: bool,
    /// How many saved days the market has.
    pub own: usize,
    pub rows: Vec<&'a SavedDay>,
}

/// The market's saved days when it has some, and `all` is not asked for;
/// otherwise the folder's. A day of a source that is gone stays listed.
#[must_use]
pub fn saved_list<'a>(
    days: &'a [SavedDay],
    provider: &str,
    symbol: &str,
    all: bool,
) -> SavedList<'a> {
    let own: Vec<&SavedDay> = days
        .iter()
        .filter(|day| day.symbol == symbol)
        .filter(|day| day.provider.is_empty() || day.provider == provider)
        .collect();
    let (count, of_asset) = (own.len(), !all && !own.is_empty());
    SavedList {
        of_asset,
        own: count,
        rows: if of_asset { own } else { days.iter().collect() },
    }
}
