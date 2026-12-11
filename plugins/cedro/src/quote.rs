//! Pure incremental state for Cedro `SQT` (`T:<sym>:<time>:...`) quote messages.
//!
//! Cedro sends incremental `:index:value` updates ending in `!`. Fields must be merged into a
//! persistent per-symbol `BTreeMap<u16, String>` rather than replacing the map on each tick.

use std::collections::BTreeMap;
use std::str::FromStr;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::time::{CivilDate, parse_yyyymmdd};

/// Market data timeliness classification reported by Cedro (`SQT` field 96 or `GUP PM`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataMode {
    Realtime,
    Delay,
    Eod,
    #[default]
    Unknown,
}

impl DataMode {
    /// Parse Cedro's `SQT` field 96 (`RT`, `D`, `EOD`) or `GUP PM` permission flag (`R`, `D`).
    pub fn from_cedro_flag(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "RT" | "R" | "REALTIME" | "REAL_TIME" => Self::Realtime,
            "D" | "DELAY" | "DELAYED" => Self::Delay,
            "EOD" | "END_OF_DAY" => Self::Eod,
            _ => Self::Unknown,
        }
    }
}

/// Snapshot of reference quote metadata extracted from a symbol's incremental `SQT` map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteReference {
    pub symbol: String,
    pub prev_close: Option<Decimal>,
    pub open: Option<Decimal>,
    pub high: Option<Decimal>,
    pub low: Option<Decimal>,
    pub last: Option<Decimal>,
    pub tick_size: Option<Decimal>,
    pub session_date: Option<String>,
    pub data_mode: DataMode,
}

/// Persistent incremental `SQT` field store for a single symbol.
#[derive(Debug, Clone, Default)]
pub struct SymbolQuoteState {
    symbol: String,
    fields: BTreeMap<u16, String>,
}

impl SymbolQuoteState {
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
            fields: BTreeMap::new(),
        }
    }

    /// Merge incremental `(index, value)` pairs into the map without discarding prior fields.
    pub fn merge(&mut self, updates: &[(u16, String)]) {
        for (idx, val) in updates {
            self.fields.insert(*idx, val.clone());
        }
    }

    /// Read a raw field by Cedro `SQT` numeric index.
    pub fn field(&self, idx: u16) -> Option<&str> {
        self.fields.get(&idx).map(String::as_str)
    }

    /// Extract the session date (`YYYYMMDD`) from field `1` or fallback field `54`.
    pub fn session_date(&self) -> Option<CivilDate> {
        self.field(1)
            .and_then(parse_yyyymmdd)
            .or_else(|| self.field(54).and_then(parse_yyyymmdd))
    }

    /// The quote states an auction or a phase that runs one (pre-opening,
    /// pre-closing, after-market pre-opening, a pause), where B3's book is
    /// crossed for real: instrument status 67 `102`, asset status 84 `3`, or
    /// group phase 88. Field 109 (BMF FIX TradingPhase) is not read: its
    /// codes are not documented. No field states nothing.
    pub fn in_auction(&self) -> bool {
        let field = |idx| self.field(idx).map(str::trim);
        field(67) == Some("102")
            || field(84) == Some("3")
            || matches!(field(88), Some("P" | "PN" | "E" | "T"))
    }

    /// Build a `QuoteReference` snapshot from the currently merged fields.
    ///
    /// If field `96` is absent or unknown, falls back to `fallback_mode` (e.g. from `GUP PM`).
    pub fn to_reference(&self, fallback_mode: DataMode) -> QuoteReference {
        let field_mode = self
            .field(96)
            .map(DataMode::from_cedro_flag)
            .unwrap_or(DataMode::Unknown);
        let data_mode = match field_mode {
            DataMode::Unknown => fallback_mode,
            explicit => explicit,
        };

        let session_date = self
            .session_date()
            .map(CivilDate::to_yyyymmdd)
            .or_else(|| non_empty_field(&self.fields, 1))
            .or_else(|| non_empty_field(&self.fields, 54));

        QuoteReference {
            symbol: self.symbol.clone(),
            prev_close: decimal_field(&self.fields, 13),
            open: decimal_field(&self.fields, 14),
            high: decimal_field(&self.fields, 11),
            low: decimal_field(&self.fields, 12),
            last: decimal_field(&self.fields, 2),
            // 110 is TickSize; 112, the minimum price increment, stands in
            // where a feed leaves 110 empty.
            // A zero tick (Cedro sends one for WIN) states nothing.
            tick_size: decimal_field(&self.fields, 110)
                .filter(|tick| *tick > Decimal::ZERO)
                .or_else(|| decimal_field(&self.fields, 112))
                .filter(|tick| *tick > Decimal::ZERO),
            session_date,
            data_mode,
        }
    }
}

fn non_empty_field(fields: &BTreeMap<u16, String>, idx: u16) -> Option<String> {
    fields
        .get(&idx)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
}

fn decimal_field(fields: &BTreeMap<u16, String>, idx: u16) -> Option<Decimal> {
    let raw = fields.get(&idx)?.trim();
    if raw.is_empty() {
        return None;
    }
    let parsed = if raw.contains(',') && !raw.contains('.') {
        Decimal::from_str(&raw.replace(',', ".")).ok()?
    } else {
        Decimal::from_str(raw).ok()?
    };
    Some(parsed.normalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_incremental_fields_without_dropping_previous_values() {
        let mut state = SymbolQuoteState::new("WINFUT");
        state.merge(&[
            (1, "20260415".into()),
            (2, "132000".into()),
            (13, "131500".into()),
            (14, "131800".into()),
            (110, "5".into()),
            (96, "RT".into()),
        ]);

        // Subsequent tick only updates high (11) and low (12).
        state.merge(&[(11, "132450".into()), (12, "131200".into())]);

        let quote = state.to_reference(DataMode::Unknown);
        assert_eq!(quote.symbol, "WINFUT");
        assert_eq!(quote.prev_close, Some(Decimal::from(131500)));
        assert_eq!(quote.open, Some(Decimal::from(131800)));
        assert_eq!(quote.high, Some(Decimal::from(132450)));
        assert_eq!(quote.low, Some(Decimal::from(131200)));
        assert_eq!(quote.last, Some(Decimal::from(132000)));
        assert_eq!(quote.tick_size, Some(Decimal::from(5)));
        assert_eq!(quote.session_date.as_deref(), Some("20260415"));
        assert_eq!(quote.data_mode, DataMode::Realtime);
    }

    #[test]
    fn the_auction_phase_is_read_from_status_and_group_phase() {
        let mut state = SymbolQuoteState::new("WINZ26");
        assert!(!state.in_auction(), "no field states nothing");
        state.merge(&[(67, "101".into()), (84, "0".into()), (88, "A".into())]);
        assert!(!state.in_auction());
        state.merge(&[(88, "P".into())]);
        assert!(state.in_auction());
        state.merge(&[(88, "A".into()), (67, "102".into())]);
        assert!(state.in_auction());
        state.merge(&[(67, "101".into()), (84, "3".into())]);
        assert!(state.in_auction());
    }

    #[test]
    fn falls_back_to_field_54_and_permission_mode() {
        let mut state = SymbolQuoteState::new("PETR4");
        state.merge(&[(54, "20260415".into()), (13, "38.50".into())]);

        let quote = state.to_reference(DataMode::Delay);
        assert_eq!(quote.session_date.as_deref(), Some("20260415"));
        assert_eq!(quote.data_mode, DataMode::Delay);
        assert_eq!(quote.prev_close, Some(Decimal::from_str("38.5").unwrap()));
    }
}
