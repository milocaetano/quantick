//! One candle request and the frames that answer it: a slice at a time, newest
//! first, each small enough for the host.

use std::future::Future;

use quantick_plugin_protocol::{PluginCandleWire, PluginToHostMsg};
use tokio::sync::mpsc::Sender;

use crate::plan::plan;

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

/// Reads the request's span a slice at a time, newest first, and sends each
/// slice's frames. `read` gives the candles of `[from_ms, to_ms]` and whether
/// they cover it. `None` once nothing listens.
pub async fn answer<F>(
    request: &CandleRequest,
    out: &Sender<PluginToHostMsg>,
    now_ms: fn() -> i64,
    read: impl Fn(i64, i64) -> F,
) -> Option<()>
where
    F: Future<Output = (Vec<PluginCandleWire>, bool)>,
{
    let end_ms = request.before_ms.unwrap_or_else(now_ms);
    // A short or failed slice makes the whole answer incomplete.
    let mut complete = true;
    for window in plan(end_ms, request.span_ms, Some(SLICE_MS)) {
        // A page of months or weeks reaches past 1970; no venue opens there.
        let (candles, whole) = read(window.from_ms.max(0), window.to_ms).await;
        complete &= whole;
        for frame in request.frames(&candles, window.last, complete) {
            out.send(frame).await.ok()?;
        }
    }
    Some(())
}

#[cfg(test)]
#[path = "candles_tests.rs"]
mod candles_tests;
