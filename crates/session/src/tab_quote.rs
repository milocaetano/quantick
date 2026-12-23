//! What a market tab says about its market besides its name: the asset's
//! icon, the last price in the instrument's decimals and the day's change
//! against the reference its venue supplied. No reference, no change: the
//! tab never derives one from the tape.
//!
//! The decimals hold still per tab ([`price_decimals`]), so a print that
//! ends in a zero does not shorten the price and shift the strip.

use std::cmp::Ordering;

use quantick_engine::Trade;
use quantick_sources::day_reference::{DayReference, VenueQuote};
use quantick_stores::config::FeedConfig;
use rust_decimal::{Decimal, RoundingStrategy};

/// The decimals a day's change is written in.
pub const CHANGE_DECIMALS: u32 = 2;

/// A tab's asset icon: a glyph on a disc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabIcon {
    pub glyph: String,
    /// The disc's colour from the feed config; `None` is the neutral disc.
    pub rgb: Option<[u8; 3]>,
}

impl TabIcon {
    /// The configured glyph and colour, else the symbol's first letter on a
    /// neutral disc.
    #[must_use]
    pub fn of(symbol: &str, configured: Option<(&str, [u8; 3])>) -> Self {
        match configured {
            Some((glyph, rgb)) => Self {
                glyph: glyph.to_owned(),
                rgb: Some(rgb),
            },
            None => Self {
                glyph: symbol
                    .chars()
                    .next()
                    .map_or_else(|| "?".to_owned(), |first| first.to_uppercase().collect()),
                rgb: None,
            },
        }
    }
}

/// The day's change as the tab writes it, and its direction for the ink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayChange {
    /// `+1.12%`, `−0.38%`, `0.00%`.
    pub text: String,
    pub sign: Ordering,
}

/// The price and the day's change a tab shows; either may be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabQuote {
    pub price: Option<String>,
    pub change: Option<DayChange>,
}

impl TabQuote {
    /// What the scene says of the quote on a tab at `stage`: the price, the
    /// day's change and the stage, each named even when missing.
    #[must_use]
    pub fn scene_words(&self, stage: crate::tab_chip::Squeeze) -> String {
        let price = self.price.as_deref().unwrap_or("none");
        let change = self.change.as_ref();
        let change = change.map_or("no venue reference", |change| change.text.as_str());
        format!("price {price}; day {change}; stage {}", stage.name())
    }
}

/// The decimals a tab writes its market's price in, fixed for the tab: the
/// configured `tick`'s, else the `venue`'s own, else the most its prices
/// have shown so far (`seen`, which never shrinks).
#[must_use]
pub fn price_decimals(tick: Option<Decimal>, venue: Option<u32>, seen: u32) -> u32 {
    let configured = tick.filter(|tick| *tick > Decimal::ZERO);
    configured
        .map(|tick| tick.scale())
        .or(venue)
        .unwrap_or(seen)
}

/// [`price_decimals`] for `symbol` on its `feed`, whose `venue` has said and
/// shown what it has: the one lookup behind every text of a tab's price.
#[must_use]
pub fn market_decimals(feed: Option<&FeedConfig>, symbol: &str, venue: &VenueQuote) -> u32 {
    let tick = feed.and_then(|feed| feed.widget_tick(symbol));
    price_decimals(tick, venue.decimals, venue.tape_decimals)
}

/// The quote for a tab whose newest print is `last`, against the venue's
/// `reference`, priced in `decimals` ([`market_decimals`]).
#[must_use]
pub fn quote(last: Option<&Trade>, reference: Option<&DayReference>, decimals: u32) -> TabQuote {
    let Some(last) = last else {
        return TabQuote::default();
    };
    let change = reference.and_then(|day| day.change_percent(last.price, last.timestamp_ms));
    TabQuote {
        price: Some(format_price(last.price, decimals)),
        change: change.map(format_change),
    }
}

/// `price` in `decimals`, without a thousands separator.
#[must_use]
pub fn format_price(price: Decimal, decimals: u32) -> String {
    let mut price = price.round_dp_with_strategy(decimals, RoundingStrategy::MidpointAwayFromZero);
    price.rescale(decimals);
    price.to_string()
}

/// A change in percent, signed, in [`CHANGE_DECIMALS`].
#[must_use]
pub fn format_change(percent: Decimal) -> DayChange {
    let rounded =
        percent.round_dp_with_strategy(CHANGE_DECIMALS, RoundingStrategy::MidpointAwayFromZero);
    let sign = rounded.cmp(&Decimal::ZERO);
    let mut size = rounded.abs();
    size.rescale(CHANGE_DECIMALS);
    let lead = match sign {
        Ordering::Greater => "+",
        Ordering::Less => "\u{2212}",
        Ordering::Equal => "",
    };
    DayChange {
        text: format!("{lead}{size}%"),
        sign,
    }
}

#[cfg(test)]
#[path = "tab_quote_tests.rs"]
mod tab_quote_tests;
