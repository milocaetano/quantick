//! A symbol's backfill split into `tape_backfill` frames the host's line limit accepts.
//!
//! **Contract:** the frames, in order, hold exactly the input prints, stably sorted by time;
//! every frame but the last says `complete: false`; an empty tape is one empty complete frame.
//! A frame closes at the first millisecond boundary once its prints would pass
//! [`MAX_BACKFILL_FRAME_BYTES`], well under the host's 4 MiB NDJSON line limit
//! (`quantick_feed_plugin::MAX_LINE_BYTES`): it never splits a run of prints sharing a
//! millisecond, because the host joins a later backfill by dropping its prints at or before the
//! newest it holds. Owner: the bridge.

use quantick_plugin_protocol::{PluginToHostMsg, PluginTradeWire};
use std::io;

use tracing::warn;

/// Bytes of serialised prints per frame: half the host's line limit, so the frame's own fields
/// and the rest of the millisecond it closes on still fit.
pub const MAX_BACKFILL_FRAME_BYTES: usize = 2 * 1024 * 1024;

/// The `tape_backfill` frames that carry `trades` for `symbol`, oldest first.
#[must_use]
pub fn backfill_frames(symbol: &str, trades: Vec<PluginTradeWire>) -> Vec<PluginToHostMsg> {
    backfill_frames_within(symbol, trades, MAX_BACKFILL_FRAME_BYTES)
}

fn backfill_frames_within(
    symbol: &str,
    mut trades: Vec<PluginTradeWire>,
    budget: usize,
) -> Vec<PluginToHostMsg> {
    // The snapshot without a journal arrives in venue order; the host joins frames by time.
    // Stable, so prints sharing a millisecond keep the venue's order.
    trades.sort_by_key(|trade| trade.timestamp_ms);
    let mut chunks: Vec<Vec<PluginTradeWire>> = Vec::new();
    let mut chunk: Vec<PluginTradeWire> = Vec::new();
    let mut chunk_bytes = 0;
    let mut largest = 0;
    for trade in trades {
        // One comma per print beside the print itself.
        let bytes = serialised_len(&trade) + 1;
        let same_ms = chunk
            .last()
            .is_some_and(|last| last.timestamp_ms == trade.timestamp_ms);
        if !chunk.is_empty() && !same_ms && chunk_bytes + bytes > budget {
            chunks.push(std::mem::take(&mut chunk));
            largest = largest.max(chunk_bytes);
            chunk_bytes = 0;
        }
        chunk_bytes += bytes;
        chunk.push(trade);
    }
    largest = largest.max(chunk_bytes);
    if !chunk.is_empty() || chunks.is_empty() {
        chunks.push(chunk);
    }
    if largest > 2 * budget {
        warn!(symbol = %symbol, bytes = largest, "One millisecond of the backfill outgrew its frame; the host may refuse the line");
    }
    let last = chunks.len() - 1;
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, trades)| PluginToHostMsg::TapeBackfill {
            symbol: symbol.to_string(),
            trades,
            complete: index == last,
        })
        .collect()
}

fn serialised_len(trade: &PluginTradeWire) -> usize {
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // A print of plain numbers and strings always serialises; a failure would only undercount.
    let _ = serde_json::to_writer(&mut count, trade);
    count.0
}

#[cfg(test)]
#[path = "backfill_frames_tests.rs"]
mod backfill_frames_tests;
