//! Ordered, provider-neutral evidence of incomplete feed delivery: how each
//! venue's own ids become the [`FeedContinuity`] the host publishes. The
//! evidence types themselves live headless in `quantick_sources::feed_event`.

pub use quantick_sources::feed_event::{FeedContinuity, FeedIntegrity};
pub use quantick_sources::seams::ResumeSeam;

use crate::FeedGap;
use quantick_engine::Trade;
use quantick_feed_mt5::SeqAnomaly;

#[cfg(test)]
mod tests;

/// The continuity an MT5 sequence anomaly reports, between the last print
/// before it and the one that revealed it.
pub(crate) fn from_mt5(anomaly: SeqAnomaly, from_ms: i64, to_ms: i64) -> FeedContinuity {
    match anomaly {
        SeqAnomaly::Gap { missing, .. } => FeedContinuity {
            gap: (to_ms >= from_ms).then_some(FeedGap { from_ms, to_ms }),
            missing_messages: Some(missing),
            non_monotonic: false,
        },
        SeqAnomaly::NotMonotonic { .. } => FeedContinuity {
            gap: None,
            missing_messages: Some(0),
            non_monotonic: true,
        },
    }
}

/// The receiver outlives Binance's individual socket connections. Tracking
/// here retains the public trade-only adapter API while publishing anomalies
/// on the same ordered channel as the trades they qualify.
#[derive(Default)]
pub(crate) struct BinanceContinuity {
    highest_id: Option<u64>,
    highest_ms: Option<i64>,
}

impl BinanceContinuity {
    #[inline]
    pub(crate) fn observe(&mut self, trade: &Trade) -> Option<FeedContinuity> {
        let event = self.highest_id.and_then(|highest| {
            if trade.agg_id > highest && trade.agg_id - highest > 1 {
                Some(FeedContinuity {
                    gap: self
                        .highest_ms
                        .filter(|from| *from <= trade.timestamp_ms)
                        .map(|from_ms| FeedGap {
                            from_ms,
                            to_ms: trade.timestamp_ms,
                        }),
                    missing_messages: Some(trade.agg_id - highest - 1),
                    non_monotonic: false,
                })
            } else if trade.agg_id <= highest {
                Some(FeedContinuity {
                    gap: None,
                    missing_messages: Some(0),
                    non_monotonic: true,
                })
            } else {
                None
            }
        });
        if self.highest_id.is_none_or(|highest| trade.agg_id > highest) {
            self.highest_id = Some(trade.agg_id);
            self.highest_ms = Some(trade.timestamp_ms);
        }
        event
    }
}

/// Session-scoped MT5 IDs cannot establish continuity across a new connection.
/// Label the first resumed print with unknown loss, never a guessed count.
#[inline]
pub(crate) fn mt5_reconnect_gap(
    trade: &Trade,
    pending_gap: &mut Option<i64>,
) -> Option<FeedContinuity> {
    pending_gap.take().map(|from_ms| FeedContinuity {
        gap: (trade.timestamp_ms >= from_ms).then_some(FeedGap {
            from_ms,
            to_ms: trade.timestamp_ms,
        }),
        missing_messages: None,
        non_monotonic: false,
    })
}
