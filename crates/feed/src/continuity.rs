//! Ordered, provider-neutral evidence of incomplete feed delivery: how each
//! venue's own ids become the [`FeedContinuity`] the host publishes.

use quantick_engine::Trade;
use quantick_feed_mt5::SeqAnomaly;
use quantick_sources::feed_event::{FeedContinuity, FeedGap};
use tracing::warn;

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

/// The one Binance tracker: the host's, so it sees the backfill and the live
/// stream, and outlives each socket. It labels a hole and never patches it:
/// the anomaly is logged and published on the same ordered channel as the
/// trades it qualifies.
#[derive(Default)]
pub(crate) struct BinanceContinuity {
    highest_id: Option<u64>,
    highest_ms: Option<i64>,
    /// The previous print's own time, whatever its id.
    last_ms: Option<i64>,
}

impl BinanceContinuity {
    /// The ids between the newest trade seen and `trade`, when any are missing.
    pub(crate) fn missing_before(&self, trade: &Trade) -> Option<std::ops::Range<u64>> {
        let missing = self.highest_id? + 1..trade.agg_id;
        (!missing.is_empty()).then_some(missing)
    }

    /// Whether `trade` is past everything seen.
    pub(crate) fn is_newer(&self, trade: &Trade) -> bool {
        self.highest_id.is_none_or(|highest| trade.agg_id > highest)
    }

    /// Continue a chart that ends at print `id`, when this session has seen
    /// none itself: its opening never came.
    pub(crate) fn resume_at(&mut self, id: u64, ms: i64) {
        if self.highest_id.is_none() {
            self.highest_id = Some(id);
            self.highest_ms = Some(ms);
        }
    }

    #[inline]
    pub(crate) fn observe(&mut self, trade: &Trade) -> Option<FeedContinuity> {
        let got = trade.agg_id;
        if let Some(last_ms) = self.last_ms.replace(trade.timestamp_ms)
            && trade.timestamp_ms < last_ms
        {
            let got_ms = trade.timestamp_ms;
            warn!(target: "quantick::feed", kind = "backwards_timestamp", last_ms, got_ms,
                "aggTrade timestamp went backwards: {got_ms} after {last_ms}");
        }
        let event = self.highest_id.and_then(|highest| {
            if got > highest && got - highest > 1 {
                let (expected, missing) = (highest + 1, got - highest - 1);
                warn!(target: "quantick::feed", kind = "gap", expected_agg_id = expected,
                    got_agg_id = got, missing,
                    "aggTrade gap: {missing} trade(s) missing between {expected} and {got}");
                Some(FeedContinuity {
                    gap: self
                        .highest_ms
                        .filter(|from| *from <= trade.timestamp_ms)
                        .map(|from_ms| FeedGap {
                            from_ms,
                            to_ms: trade.timestamp_ms,
                        }),
                    missing_messages: Some(missing),
                    non_monotonic: false,
                })
            } else if got <= highest {
                if got == highest {
                    warn!(target: "quantick::feed", kind = "duplicate", agg_id = got,
                        "aggTrade duplicate: {got} seen again");
                } else {
                    warn!(target: "quantick::feed", kind = "out_of_order", last_agg_id = highest,
                        got_agg_id = got, "aggTrade out of order: {got} arrived after {highest}");
                }
                Some(FeedContinuity {
                    gap: None,
                    missing_messages: Some(0),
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
