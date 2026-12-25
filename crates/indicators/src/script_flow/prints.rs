//! `data: ["prints"]`: the bar's own trades in time order, and whether the
//! trade timeline has a feed gap inside the bar.
//!
//! A script reads `prints`, `null` when the bar has no prints to give, and
//! `printsMissing`, which then says why. `gap` is `true` or `false` only
//! where the timeline is known; elsewhere it is `null`, never `false`.

use std::sync::Arc;

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use serde_json::{Map, Value, json};

use super::{BarFlow, Kind};

/// The most prints a script reads for one bar: the first to arrive, in time
/// order. Past it, `truncated` is true and `total` still counts every print,
/// and building a bar's prints costs the same however long the bar runs.
pub const MAX_PRINTS: usize = 2_048;

pub(super) const KIND: Kind = Kind {
    name: "prints",
    empty: |globals| write(&BarFlow::default(), globals),
    write,
    // Kept for every bar, prints would copy the chart's tape.
    // A reason a bar has none stays.
    forget: Some(|flow| {
        if let Prints::Given(_) = flow.prints {
            flow.prints = Prints::default();
        }
    }),
};

fn write(flow: &BarFlow, globals: &mut Map<String, Value>) {
    let (prints, missing) = match &flow.prints {
        Prints::Given(prints) => (prints.json(), Value::Null),
        Prints::Missing(why) => (Value::Null, json!(why.as_str())),
    };
    globals.insert("prints".to_owned(), prints);
    globals.insert("printsMissing".to_owned(), missing);
    globals.insert("gap".to_owned(), flow.gap.map_or(Value::Null, Value::Bool));
}

/// A bar's prints, or why a script reads none.
#[derive(Debug, Clone, PartialEq)]
pub enum Prints {
    /// Exactly the bar's own trades, built once and shared by every script.
    Given(Arc<BarPrints>),
    Missing(PrintsMissing),
}

impl Default for Prints {
    fn default() -> Self {
        Self::Missing(PrintsMissing::NotGiven)
    }
}

/// Why a bar reads `prints` as `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintsMissing {
    /// A venue's history candle, or a bar merged with one: it summarises
    /// prints the chart never held.
    Candle,
    /// The bar reached the script without its prints, as the steps of a
    /// forming bar's preview and an armed alarm's bars do.
    NotGiven,
}

impl PrintsMissing {
    /// The text `printsMissing` reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candle => "candle",
            Self::NotGiven => "not_given",
        }
    }
}

/// One bar's prints, oldest first, at most [`MAX_PRINTS`] of them.
#[derive(Debug, Clone, PartialEq)]
pub struct BarPrints {
    pub time: Vec<f64>,
    pub price: Vec<f64>,
    pub size: Vec<f64>,
    pub side: Vec<Side>,
    /// How many prints the bar holds, kept or not.
    pub total: usize,
}

impl BarPrints {
    /// `trades`, the bar's own in arrival order, `total` of them, as a
    /// script reads them: the first [`MAX_PRINTS`] to arrive, in time order,
    /// a tie in arrival order. Reads no further than that.
    #[must_use]
    pub fn of<'a>(trades: impl IntoIterator<Item = &'a Trade>, total: usize) -> Self {
        let mut trades: Vec<&Trade> = trades.into_iter().take(MAX_PRINTS).collect();
        // Stable: prints stamped the same millisecond keep arrival order.
        trades.sort_by_key(|trade| trade.timestamp_ms);
        let total = total.max(trades.len());
        let mut prints = Self {
            time: Vec::with_capacity(trades.len()),
            price: Vec::with_capacity(trades.len()),
            size: Vec::with_capacity(trades.len()),
            side: Vec::with_capacity(trades.len()),
            total,
        };
        for trade in trades {
            // Exact for any epoch millisecond below 2^53.
            prints.time.push(trade.timestamp_ms as f64);
            prints.price.push(to_f64(trade.price));
            prints.size.push(to_f64(trade.quantity));
            prints.side.push(trade.side);
        }
        prints
    }

    /// Whether the bar holds more prints than were kept.
    #[must_use]
    pub fn truncated(&self) -> bool {
        self.total > self.time.len()
    }

    fn json(&self) -> Value {
        let side: Vec<&str> = (self.side.iter())
            .map(|side| match side {
                Side::Buy => "buy",
                Side::Sell => "sell",
            })
            .collect();
        json!({
            "time": self.time,
            "price": self.price,
            "size": self.size,
            "side": side,
            "total": self.total,
            "truncated": self.truncated(),
        })
    }
}

/// Whether one of `gaps` lost data in the stretch a bar answers for, after
/// `after_ms` through `through_ms`. A gap is the last instant heard before a
/// silence and the first after it; what was lost lies between the two, or
/// at the instant itself when both are equal.
#[must_use]
pub fn touches_gap(after_ms: i64, through_ms: i64, gaps: &[(i64, i64)]) -> bool {
    (gaps.iter()).any(|&(from, to)| from < through_ms && to.max(from.saturating_add(1)) > after_ms)
}

/// `Decimal` to `f64`, as the series convert it: an unrepresentable value
/// reads `NaN`, never a wrong number.
fn to_f64(value: Decimal) -> f64 {
    value.to_f64().unwrap_or(f64::NAN)
}

#[cfg(test)]
#[path = "prints_tests.rs"]
mod tests;
