//! Deal counter readings from the deal counts plugins stamp on their prints
//! (`PluginTradeWire::deal_count`), so a plugin that folds several exchange deals into one print
//! still cuts `trades` bars on deals.
//!
//! The count is the hub's own, from the first counted print, not the venue's session counter:
//! bars fall on multiples since the feed connected. A reading is taken as a print opens a new
//! [`READING_STEP_MS`] step and sums every deal stamped before it, so how a venue folds the deals
//! of one instant never moves a reading. A print older than the newest counted one is a re-sent
//! tape and is not counted.

use std::collections::BTreeMap;

use quantick_engine::DealSample;
use quantick_sources::plugin::PluginTradeWire;

/// Tape time between two readings: fine enough for deal bars, coarse enough to record.
pub const READING_STEP_MS: i64 = 1_000;

/// Running deal count per symbol: `(deals so far, newest counted print time)`.
#[derive(Debug, Default)]
pub(crate) struct DealTally {
    by_symbol: BTreeMap<String, (u64, i64)>,
}

impl DealTally {
    /// Count `print`'s deals; returns the reading to deliver ahead of it when it opens a new step.
    pub(crate) fn count(&mut self, symbol: &str, print: &PluginTradeWire) -> Option<DealSample> {
        let deals = print.deal_count?;
        let time = print.timestamp_ms;
        let Some((total, newest)) = self.by_symbol.get_mut(symbol) else {
            self.by_symbol.insert(symbol.to_string(), (deals, time));
            return None;
        };
        if time < *newest {
            return None;
        }
        let reading = (time.div_euclid(READING_STEP_MS) > newest.div_euclid(READING_STEP_MS))
            .then_some(DealSample {
                time_ms: *newest,
                session_deals: *total,
            });
        *total = total.saturating_add(deals);
        *newest = time;
        reading
    }
}

#[cfg(test)]
#[path = "deal_tally_tests.rs"]
mod deal_tally_tests;
