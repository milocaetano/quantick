//! `[broker.plugins.<id>.symbols]`: which contract an execution plugin trades
//! for a chart's symbol. Exact names only; nothing here guesses a contract,
//! and the caller says what day it is.

use std::collections::BTreeMap;

use quantick_engine::civil::{CivilDate, parse_iso_date};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, de::Error as _};

use crate::error::SourceError;

/// What a chart symbol trades as: `{ symbol = "EXEC", tick = "5", until = "YYYY-MM-DD" }`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapped {
    /// The execution symbol, exactly as the broker names it.
    pub symbol: String,
    /// The execution symbol's price step.
    pub tick: Decimal,
    /// The last day the mapping holds, that day included. Absent, it does
    /// not expire.
    #[serde(default, deserialize_with = "iso_date")]
    pub until: Option<CivilDate>,
}

fn iso_date<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<CivilDate>, D::Error> {
    let text = String::deserialize(deserializer)?;
    parse_iso_date(&text).map(Some).ok_or_else(|| {
        D::Error::custom(format!(
            "until is '{text}', which is not a date written \"YYYY-MM-DD\""
        ))
    })
}

const UNMAPPED: &str =
    "this chart's symbol is not in [broker.plugins.<id>.symbols]; add the contract it trades";
const EXPIRED: &str = "this chart's entry in [broker.plugins.<id>.symbols] is past its until \
                       date; update the contract it trades";

/// Why a chart's symbol has no contract to trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MapRefusal {
    /// The table has no entry for the symbol.
    #[error("{}", UNMAPPED)]
    Unmapped,
    /// The entry's `until` day has passed.
    #[error("{}", EXPIRED)]
    Expired,
}

impl MapRefusal {
    /// The sentence the trader reads.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Unmapped => UNMAPPED,
            Self::Expired => EXPIRED,
        }
    }
}

/// Chart symbol to execution contract, for one plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct SymbolMap(BTreeMap<String, Mapped>);

impl SymbolMap {
    /// The contract `chart_symbol` trades on `today`.
    ///
    /// # Errors
    ///
    /// [`MapRefusal`] when the symbol is not listed, or its entry has expired.
    pub fn resolve(&self, chart_symbol: &str, today: CivilDate) -> Result<&Mapped, MapRefusal> {
        let mapped = self.0.get(chart_symbol).ok_or(MapRefusal::Unmapped)?;
        match mapped.until {
            Some(until) if today > until => Err(MapRefusal::Expired),
            _ => Ok(mapped),
        }
    }

    /// Every chart symbol with its contract, in symbol order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Mapped)> {
        self.0
            .iter()
            .map(|(chart, mapped)| (chart.as_str(), mapped))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Check every entry; `table` is the map's own key, for the message.
    pub(super) fn validate(&self, table: &str) -> Result<(), SourceError> {
        for (chart, mapped) in self.iter() {
            for (what, symbol) in [("chart", chart), ("execution", mapped.symbol.as_str())] {
                if symbol.is_empty() || symbol.trim() != symbol {
                    return Err(SourceError::invalid(format!(
                        "{table} has the {what} symbol '{symbol}' in the entry for '{chart}'; a \
                         symbol is matched exactly, so it can be neither empty nor padded"
                    )));
                }
            }
            if mapped.tick <= Decimal::ZERO {
                return Err(SourceError::invalid(format!(
                    "{table}.{chart}.tick is {}; a price step must be above 0",
                    mapped.tick
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "broker_symbols_tests.rs"]
mod tests;
