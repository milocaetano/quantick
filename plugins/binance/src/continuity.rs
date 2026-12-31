//! What the venue's aggregate ids say about the tape: it labels a hole and
//! never patches it. One tracker sees the history and the live stream of a
//! symbol, and outlives each socket.

use tracing::warn;

use crate::wire::Trade;

/// An incomplete or disordered stretch, as quantick is told of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub from_ms: i64,
    pub to_ms: i64,
    pub missing: u64,
    /// A repeated or backwards id, not a stretch.
    pub non_monotonic: bool,
}

#[derive(Debug, Default)]
pub struct Continuity {
    highest_id: Option<u64>,
    highest_ms: Option<i64>,
    /// The previous print's own time, whatever its id.
    last_ms: Option<i64>,
}

impl Continuity {
    /// The ids between the newest trade seen and `trade`, when any are missing.
    #[must_use]
    pub fn missing_before(&self, trade: &Trade) -> Option<std::ops::Range<u64>> {
        let missing = self.highest_id? + 1..trade.agg_id;
        (!missing.is_empty()).then_some(missing)
    }

    /// Whether `trade` is past everything seen.
    #[must_use]
    pub fn is_newer(&self, trade: &Trade) -> bool {
        self.highest_id.is_none_or(|highest| trade.agg_id > highest)
    }

    pub fn observe(&mut self, trade: &Trade) -> Option<Gap> {
        let got = trade.agg_id;
        if let Some(last_ms) = self.last_ms.replace(trade.timestamp_ms)
            && trade.timestamp_ms < last_ms
        {
            let got_ms = trade.timestamp_ms;
            warn!(
                kind = "backwards_timestamp",
                last_ms, got_ms, "aggTrade timestamp went backwards"
            );
        }
        let gap = self.highest_id.and_then(|highest| {
            let to_ms = trade.timestamp_ms;
            let from_ms = self.highest_ms.map_or(to_ms, |from| from.min(to_ms));
            if got > highest && got - highest > 1 {
                let missing = got - highest - 1;
                warn!(
                    kind = "gap",
                    expected_agg_id = highest + 1,
                    got_agg_id = got,
                    missing,
                    "aggTrade gap"
                );
                Some(Gap {
                    from_ms,
                    to_ms,
                    missing,
                    non_monotonic: false,
                })
            } else if got <= highest {
                if got == highest {
                    warn!(kind = "duplicate", got_agg_id = got, "aggTrade duplicate");
                } else {
                    warn!(
                        kind = "out_of_order",
                        got_agg_id = got,
                        highest_agg_id = highest,
                        "aggTrade out of order"
                    );
                }
                Some(Gap {
                    from_ms,
                    to_ms,
                    missing: 0,
                    non_monotonic: true,
                })
            } else {
                None
            }
        });
        if self.highest_id.is_none_or(|highest| got > highest) {
            self.highest_id = Some(got);
            self.highest_ms = Some(trade.timestamp_ms);
        }
        gap
    }
}

#[cfg(test)]
#[path = "continuity_tests.rs"]
mod continuity_tests;
