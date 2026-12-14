//! Folds Cedro's per-fill prints into one print per aggression. B3 reports every fill of one
//! aggressor order as its own trade; fills sharing exchange time, price and a known aggressor side
//! become one print with summed quantity and `deal_count` (Unknown never merges: it may be two
//! orders). The first fill's `trade_id` names the print.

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
            return None;
        }
        self.pending.insert(symbol.to_string(), fill)
    }

    /// Release every pending print, in symbol order.
    pub fn drain(&mut self) -> Vec<(String, PluginTradeWire)> {
        std::mem::take(&mut self.pending).into_iter().collect()
    }
}

#[cfg(test)]
#[path = "coalesce_tests.rs"]
mod coalesce_tests;
