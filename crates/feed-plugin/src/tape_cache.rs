//! The tape a plugin session already delivered, per symbol, for a late subscriber.
//!
//! **Contract:** the plugin sends one `tape_backfill` per symbol subscription, to whoever was
//! subscribed then. A second tab on the same symbol subscribes later and never hears it; the hub
//! hands that tab [`TapeCache::replay`] instead: every backfill and live print so far, the
//! unrecorded stretches the plugin marked, and the `connected` word the symbol already got.
//! Bounded near [`MAX_CACHED_PRINTS`]; past it the oldest prints fall off, so the late tab's
//! backfill starts later rather than the host growing without end. Owner: the session hub.

use std::collections::BTreeMap;

use quantick_engine::Trade;
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};

/// Prints kept per symbol: a busy futures day after deal coalescing, with room.
pub const MAX_CACHED_PRINTS: usize = 1_500_000;

#[derive(Debug, Default)]
struct SymbolTape {
    trades: Vec<Trade>,
    gaps: Vec<FeedGap>,
    connected: bool,
}

/// What a late subscriber is told, in order, before it streams live.
pub struct Replay {
    pub events: Vec<FeedEvent>,
    pub connected: bool,
}

/// Every symbol's delivered tape; a symbol is held from its backfill until it is forgotten.
#[derive(Debug, Default)]
pub struct TapeCache {
    by_symbol: BTreeMap<String, SymbolTape>,
}

impl TapeCache {
    /// The first backfill opens the symbol's tape. A later one (the plugin resubscribed after
    /// losing its venue) joins it the way the chart takes it: appended, its prints at or before
    /// the newest held dropped, so a plugin that resends its whole window adds nothing twice.
    pub fn backfilled(&mut self, symbol: &str, trades: &[Trade]) {
        let tape = self.by_symbol.entry(symbol.to_string()).or_default();
        tape.connected = false;
        let newest = tape.trades.last().map_or(i64::MIN, |t| t.timestamp_ms);
        let fresh = trades.partition_point(|t| t.timestamp_ms <= newest);
        Self::extend(tape, &trades[fresh..]);
    }

    /// The newest print held for `symbol`.
    #[must_use]
    pub fn newest_ms(&self, symbol: &str) -> Option<i64> {
        let tape = self.by_symbol.get(symbol)?;
        tape.trades.last().map(|trade| trade.timestamp_ms)
    }

    /// Live prints join a symbol whose backfill was held; before it there is nothing to join.
    pub fn live(&mut self, symbol: &str, trades: &[Trade]) {
        if let Some(tape) = self.by_symbol.get_mut(symbol) {
            Self::extend(tape, trades);
        }
    }

    pub fn gap(&mut self, symbol: &str, gap: FeedGap) {
        if let Some(tape) = self.by_symbol.get_mut(symbol) {
            tape.gaps.push(gap);
        }
    }

    /// The symbol's link state as its notices said; `None` speaks for every symbol.
    pub fn connected(&mut self, symbol: Option<&str>, connected: bool) {
        for (name, tape) in &mut self.by_symbol {
            if symbol.is_none_or(|s| s == name) {
                tape.connected = connected;
            }
        }
    }

    pub fn forget(&mut self, symbol: &str) {
        self.by_symbol.remove(symbol);
    }

    /// What a subscriber joining `symbol` now must hear; `None` before its backfill.
    #[must_use]
    pub fn replay(&self, symbol: &str) -> Option<Replay> {
        let tape = self.by_symbol.get(symbol)?;
        let mut events = vec![FeedEvent::Backfilled(tape.trades.clone())];
        events.extend(
            (tape.gaps.iter()).map(|&gap| FeedEvent::Continuity(FeedContinuity::unrecorded(gap))),
        );
        Some(Replay {
            events,
            connected: tape.connected,
        })
    }

    fn extend(tape: &mut SymbolTape, trades: &[Trade]) {
        tape.trades.extend_from_slice(trades);
        // Trimmed an eighth at a time, so a full cache does not shift every print per live one.
        if tape.trades.len() > MAX_CACHED_PRINTS + MAX_CACHED_PRINTS / 8 {
            let over = tape.trades.len() - MAX_CACHED_PRINTS;
            tape.trades.drain(..over);
        }
    }
}

#[cfg(test)]
#[path = "tape_cache_tests.rs"]
mod tape_cache_tests;
