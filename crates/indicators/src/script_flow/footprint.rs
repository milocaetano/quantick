//! `data: ["footprint"]`: the bar's own ladder, as parallel arrays.
//!
//! A script reads `footprint`, `null` when the bar has no ladder of its own,
//! and `footprintMissing`, which then says why. An approximated ladder, a
//! spread inferred from a candle's summary, is never a source.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use quantick_engine::BarFootprint;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use serde_json::{Map, Value, json};

use super::{BarFlow, Kind};

/// The most rows a script reads for one bar. Past it, rows merge in pairs
/// until they fit, and the ladder reads `aggregated`.
pub const MAX_FOOTPRINT_ROWS: usize = 512;

pub(super) const KIND: Kind = Kind {
    name: "footprint",
    empty: |globals| write(&BarFlow::default(), globals),
    write,
};

fn write(flow: &BarFlow, globals: &mut Map<String, Value>) {
    let (rows, missing) = match &flow.footprint {
        Footprint::Ladder(ladder) => (ladder.rows().json(), Value::Null),
        Footprint::Missing(why) => (Value::Null, json!(why.as_str())),
    };
    globals.insert("footprint".to_owned(), rows);
    globals.insert("footprintMissing".to_owned(), missing);
}

/// A bar's ladder, or why a script reads none.
#[derive(Debug, Clone, PartialEq)]
pub enum Footprint {
    /// The ladder of exactly the bar's own trades, shared by every script.
    Ladder(Arc<Ladder>),
    Missing(FootprintMissing),
}

impl Default for Footprint {
    fn default() -> Self {
        Self::Missing(FootprintMissing::NotGiven)
    }
}

/// Why a bar reads `footprint` as `null`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FootprintMissing {
    /// The bar has no ladder of its own, as while footprints are off or for
    /// a venue's history candles.
    NoLadder,
    /// The only ladder is spread from the bar's summary: its placement is
    /// inferred, so it is not given.
    Approximated,
    /// The bar reached the script without its ladder, as the steps of a
    /// forming bar's preview and an armed alarm's bars do.
    NotGiven,
}

impl FootprintMissing {
    /// The text `footprintMissing` reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoLadder => "no_ladder",
            Self::Approximated => "approximated",
            Self::NotGiven => "not_given",
        }
    }
}

/// An engine ladder and its rows, built the first time a script reads them
/// and then shared: a bar no script asks about never builds them.
#[derive(Debug)]
pub struct Ladder {
    ladder: BarFootprint,
    rows: OnceLock<FootprintRows>,
}

impl Ladder {
    #[must_use]
    pub fn new(ladder: BarFootprint) -> Self {
        Self {
            ladder,
            rows: OnceLock::new(),
        }
    }

    /// The rows a script reads.
    pub fn rows(&self) -> &FootprintRows {
        self.rows.get_or_init(|| FootprintRows::of(&self.ladder))
    }
}

impl PartialEq for Ladder {
    fn eq(&self, other: &Self) -> bool {
        self.ladder == other.ladder
    }
}

/// One bar's ladder, lowest row first: the rows that traded, each priced at
/// its lower edge.
#[derive(Debug, Clone, PartialEq)]
pub struct FootprintRows {
    pub price: Vec<f64>,
    pub buy: Vec<f64>,
    pub sell: Vec<f64>,
    pub trades: Vec<f64>,
    /// The width of one row.
    pub row: f64,
    /// True when rows were widened, by the engine's level cap or by
    /// [`MAX_FOOTPRINT_ROWS`].
    pub aggregated: bool,
}

impl FootprintRows {
    /// `ladder` as a script reads it, its rows merged in pairs until at most
    /// [`MAX_FOOTPRINT_ROWS`] remain. Merging is exact: the sums are added
    /// as decimals before they become numbers.
    #[must_use]
    pub fn of(ladder: &BarFootprint) -> Self {
        let mut levels: BTreeMap<i64, (Decimal, Decimal, u64)> = (ladder.levels().iter())
            .map(|(&bucket, level)| (bucket, (level.buy, level.sell, level.trade_count)))
            .collect();
        let mut width = ladder.group();
        let mut aggregated = ladder.is_aggregated();
        while levels.len() > MAX_FOOTPRINT_ROWS {
            levels = halved(levels);
            width = width.saturating_mul(Decimal::TWO);
            aggregated = true;
        }
        let mut rows = Self {
            price: Vec::with_capacity(levels.len()),
            buy: Vec::with_capacity(levels.len()),
            sell: Vec::with_capacity(levels.len()),
            trades: Vec::with_capacity(levels.len()),
            row: to_f64(width),
            aggregated,
        };
        for (bucket, (buy, sell, trades)) in levels {
            rows.price
                .push(to_f64(width.saturating_mul(Decimal::from(bucket))));
            rows.buy.push(to_f64(buy));
            rows.sell.push(to_f64(sell));
            // Exact below 2^53 trades in one row.
            rows.trades.push(trades as f64);
        }
        rows
    }

    fn json(&self) -> Value {
        json!({
            "price": self.price,
            "buy": self.buy,
            "sell": self.sell,
            "trades": self.trades,
            "row": self.row,
            "aggregated": self.aggregated,
        })
    }
}

/// Merge row pairs by integer halving, as the engine widens a ladder:
/// `floor(floor(p / w) / 2) == floor(p / 2w)`.
fn halved(
    levels: BTreeMap<i64, (Decimal, Decimal, u64)>,
) -> BTreeMap<i64, (Decimal, Decimal, u64)> {
    let mut merged: BTreeMap<i64, (Decimal, Decimal, u64)> = BTreeMap::new();
    for (bucket, (buy, sell, trades)) in levels {
        let row = merged.entry(bucket.div_euclid(2)).or_default();
        row.0 = row.0.saturating_add(buy);
        row.1 = row.1.saturating_add(sell);
        row.2 = row.2.saturating_add(trades);
    }
    merged
}

/// `Decimal` to `f64`, as the series convert it: an unrepresentable value
/// reads `NaN`, never a wrong number.
fn to_f64(value: Decimal) -> f64 {
    value.to_f64().unwrap_or(f64::NAN)
}

#[cfg(test)]
#[path = "footprint_tests.rs"]
mod tests;
