//! One symbol's synchronized book, as quantick is told of it. A book out of
//! sequence is dropped and said (`book_down`), never patched.

use quantick_plugin_protocol::{PluginBookCoverage, PluginBookLevelWire, PluginToHostMsg};
use tokio::sync::mpsc;

use crate::BinanceMarket;
use crate::backoff::{Backoff, DEFAULT_IDLE_TIMEOUT_SECS};
use crate::depth::{
    BinanceDepthHttp, DepthEvent, DepthLevel, DepthSessionConfig, DepthStatus,
    run_depth_with_reconnect,
};
use crate::outbound::{Outbound, Task};
use crate::reference::tick_quote;

/// REST levels per side asked for, unless `QUANTICK_BOOK_DEPTH` says.
pub const DEFAULT_BOOK_DEPTH: u16 = 1_000;

const CHANNEL: usize = 8_192;

/// The levels of `raw`, within what the venue serves a snapshot with.
#[must_use]
pub fn book_depth(raw: Option<&str>) -> u16 {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .map_or(DEFAULT_BOOK_DEPTH, |value| {
            value.clamp(1, usize::from(crate::depth::MAX_DEPTH_LIMIT)) as u16
        })
}

/// Where the book is read.
#[derive(Debug, Clone)]
pub struct BookSource {
    pub http: BinanceDepthHttp,
    pub ws_base: String,
    pub market: BinanceMarket,
    pub depth: u16,
}

fn levels(raw: Vec<DepthLevel>) -> Vec<PluginBookLevelWire> {
    raw.into_iter()
        .map(|level| PluginBookLevelWire {
            price: level.price,
            quantity: level.quantity,
        })
        .collect()
}

/// The frames of one capture event: a snapshot is preceded by the tick read
/// with it, which the host puts on the image.
pub fn frames(symbol: &str, event: DepthEvent) -> impl Iterator<Item = PluginToHostMsg> {
    let tick = match &event {
        DepthEvent::Snapshot { price_step, .. } => price_step.map(|tick| tick_quote(symbol, tick)),
        _ => None,
    };
    tick.into_iter().chain(frame(symbol, event))
}

fn frame(symbol: &str, event: DepthEvent) -> Option<PluginToHostMsg> {
    let symbol = symbol.to_owned();
    let down = |resyncing| PluginToHostMsg::BookDown {
        symbol: symbol.clone(),
        resyncing,
    };
    match event {
        DepthEvent::Status { status, .. } => match status {
            DepthStatus::Resyncing { .. } => Some(down(true)),
            DepthStatus::Disconnected { .. } => Some(down(false)),
            _ => None,
        },
        DepthEvent::Snapshot {
            effective_at_ms,
            snapshot,
            ..
        } => Some(PluginToHostMsg::BookSnapshot {
            symbol,
            timestamp_ms: effective_at_ms,
            sequence: Some(snapshot.last_update_id),
            coverage: Some(PluginBookCoverage::Limited(
                u32::try_from(snapshot.levels_per_side).unwrap_or(u32::MAX),
            )),
            bids: levels(snapshot.bids),
            asks: levels(snapshot.asks),
        }),
        DepthEvent::Update {
            event_time_ms,
            delta,
            ..
        } => Some(PluginToHostMsg::BookDelta {
            symbol,
            timestamp_ms: event_time_ms,
            sequence: Some(delta.final_update_id),
            bids: levels(delta.bids),
            asks: levels(delta.asks),
        }),
    }
}

/// Capture `symbol`'s book until the task is dropped. `epoch` seeds the
/// generation and the retry jitter.
pub async fn run(symbol: String, source: BookSource, out: Outbound) {
    let (events_tx, mut events) = mpsc::channel(CHANNEL);
    let (venue, epoch) = (symbol.clone(), out.epoch);
    let _capture = Task(tokio::spawn(async move {
        let config = DepthSessionConfig {
            market: source.market,
            snapshot_limit: source.depth,
            initial_generation: epoch,
            idle_timeout: std::time::Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS),
            ..DepthSessionConfig::default()
        };
        let backoff = Backoff::for_feed(0xD1B5_4A32_D192_ED03 ^ epoch);
        run_depth_with_reconnect(
            &source.ws_base,
            &venue,
            &source.http,
            &events_tx,
            config,
            backoff,
        )
        .await;
    }));
    while let Some(event) = events.recv().await {
        for message in frames(&symbol, event) {
            if out.send(message).await.is_none() {
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "book_feed_tests.rs"]
mod book_feed_tests;
