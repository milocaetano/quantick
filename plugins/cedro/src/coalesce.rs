//! Folds Cedro's per-fill prints into one print per aggression. B3 reports every fill of one
//! aggressor order as its own trade; fills sharing exchange time, price and a known aggressor side
//! become one print with summed quantity and `deal_count` (Unknown never merges: it may be two
//! orders). The smallest numeric `trade_id` names the print (else the first fill's), so a snapshot
//! sent newest-first names a print exactly as the live stream did and the tape journal can dedup it.

use std::collections::BTreeMap;

use crate::plugin_wire::PluginTradeWire;
use crate::protocol::Aggressor;

/// One pending print per symbol, held until a differing fill or a flush releases it.
#[derive(Debug, Default)]
pub struct FillCoalescer {
    pending: BTreeMap<String, PluginTradeWire>,
}

impl FillCoalescer {
    /// Fold `fill` into `symbol`'s pending print; returns the print it displaces, if any.
    pub fn push(&mut self, symbol: &str, fill: PluginTradeWire) -> Option<PluginTradeWire> {
        if let Some(print) = self.pending.get_mut(symbol)
            && print.side != Aggressor::Unknown
            && (print.timestamp_ms, print.price, print.side)
                == (fill.timestamp_ms, fill.price, fill.side)
        {
            print.quantity += fill.quantity;
            print.deal_count = Some(print.deal_count.unwrap_or(1) + fill.deal_count.unwrap_or(1));
            if numeric_id(&fill) < numeric_id(print) {
                print.trade_id = fill.trade_id;
            }
            return None;
        }
        self.pending.insert(symbol.to_string(), fill)
    }

    /// Release every pending print, in symbol order.
    pub fn drain(&mut self) -> Vec<(String, PluginTradeWire)> {
        std::mem::take(&mut self.pending).into_iter().collect()
    }
}

/// The print's id as a number; a missing or non-numeric id sorts last and is never preferred.
pub(crate) fn numeric_id(print: &PluginTradeWire) -> u64 {
    print
        .trade_id
        .as_deref()
        .and_then(|id| id.parse().ok())
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "coalesce_tests.rs"]
mod coalesce_tests;
