//! One candle request and the frames that answer it: a slice at a time, newest
//! first, each small enough for the host.

use quantick_plugin_protocol::{PluginCandleWire, PluginToHostMsg};

/// How much of a span one slice covers: two days, so the chart fills from the
/// right while the rest is read.
pub const SLICE_MS: i64 = 2 * 24 * 60 * 60 * 1_000;

/// Candles of one frame, well under the host's line limit.
pub const CANDLES_PER_FRAME: usize = 5_000;

/// One `fetch_ohlcv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandleRequest {
    pub request_id: u64,
    pub symbol: String,
    pub interval_ms: i64,
    pub span_ms: i64,
    pub before_ms: Option<i64>,
}

impl CandleRequest {
    /// One frame of the answer.
    #[must_use]
    pub fn frame(
        &self,
        candles: Vec<PluginCandleWire>,
        is_last: bool,
        incomplete: bool,
    ) -> PluginToHostMsg {
        PluginToHostMsg::OhlcvHistory {
            request_id: self.request_id,
            symbol: self.symbol.clone(),
            interval_ms: self.interval_ms,
            candles,
            is_last,
            incomplete,
        }
    }

    /// The frames of one slice: newest first, only the request's very last one
    /// saying so.
    #[must_use]
    pub fn frames(
        &self,
        candles: &[PluginCandleWire],
        last_slice: bool,
        complete: bool,
    ) -> Vec<PluginToHostMsg> {
        let mut frames: Vec<_> = (candles.rchunks(CANDLES_PER_FRAME))
            .map(|chunk| self.frame(chunk.to_vec(), false, false))
            .collect();
        if frames.is_empty() {
            frames.push(self.frame(Vec::new(), false, false));
        }
        if let Some(PluginToHostMsg::OhlcvHistory {
            is_last,
            incomplete,
            ..
        }) = frames.last_mut()
        {
            *is_last = last_slice;
            *incomplete = last_slice && !complete;
        }
        frames
    }
}

#[cfg(test)]
#[path = "candles_tests.rs"]
mod candles_tests;
