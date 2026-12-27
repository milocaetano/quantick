//! Hyperliquid backend for the provider-neutral app feed bridge.
//!
//! A reconnecting WebSocket starts with the venue's recovery batch and then
//! carries factual aggressor-side prints. Preserving each venue batch through
//! the app bridge avoids per-trade channel overhead. A separately cancellable
//! `l2Book` connection publishes the visible 20-level book through the same
//! neutral [`DepthEvent`] channel Binance and MetaTrader use.

use quantick_engine::invariant::Invariant;
use std::ops::ControlFlow;

use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tracing::{info, warn};

use quantick_engine::Trade;
use quantick_feed_hyperliquid::{
    CANDLE_INTERVAL_1D, HYPERLIQUID_WS_URL, MappedBatch, TradeMapper,
    depth::{DepthEvent, HYPERLIQUID_LEVELS_PER_SIDE, run_depth_with_reconnect},
    fetch_candle_history, run_trades_with_reconnect,
};
use quantick_sources::reconnect::Backoff;

use super::{FeedCommand, FeedHandle, connection_notice};
use crate::venue_loop::{
    CommandPlan, Slot, answer_unsupported_interval, ohlcv_reply_frees_slot, plan_command,
    send_or_break,
};
use quantick_sources::config::ProviderKind;
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedNotice};

const BOOK_EVENT_CHANNEL_CAPACITY: usize = 8_192;
const FEED_EVENT_CHANNEL_CAPACITY: usize = 4_096;
const TRADE_BATCH_CHANNEL_CAPACITY: usize = 1_024;
const COMMAND_CHANNEL_CAPACITY: usize = 16;
const NOTICE_CHANNEL_CAPACITY: usize = 32;
const FEED_RUNTIME_WORKERS: usize = 2;
const STARTUP_RECOVERY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const TRADE_RECONNECT_SEED: u64 = 0x4859_5045_525F_5452;
const DEPTH_RECONNECT_SEED: u64 = 0x4859_5045_525F_4C32;

/// Start the selected Hyperliquid perpetual on a background runtime.
#[must_use]
pub fn spawn(symbol: &str) -> FeedHandle {
    let (tx, rx) = mpsc::channel(FEED_EVENT_CHANNEL_CAPACITY);
    let (book_tx, book_rx) = mpsc::channel(BOOK_EVENT_CHANNEL_CAPACITY);
    let (notice_tx, notice_rx) = mpsc::channel(NOTICE_CHANNEL_CAPACITY);
    let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_CHANNEL_CAPACITY);
    let symbol = symbol.to_owned();
    std::thread::Builder::new()
        .name("quantick-hyperliquid-feed".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(FEED_RUNTIME_WORKERS)
                .enable_all()
                .build()
                .invariant("build Hyperliquid feed runtime");
            runtime.block_on(feed_task(symbol, tx, book_tx, notice_tx, cmd_rx));
        })
        .invariant("spawn Hyperliquid feed thread");

    FeedHandle {
        events: rx,
        book_events: book_rx,
        notices: notice_rx,
        capabilities: super::fixed_capabilities(ProviderKind::Hyperliquid.capabilities()),
        // A web-socket venue stamps a trade and quantick reads it: there is no
        // hop between those two to attribute a delay to.
        latency: super::unsplit_latency(),
        commands: cmd_tx,
        replay: None,
    }
}

async fn feed_task(
    symbol: String,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    mut cmd_rx: mpsc::Receiver<FeedCommand>,
) {
    let symbol = symbol.to_uppercase();
    let mapper = TradeMapper::new(&symbol);
    let (live_tx, mut live_rx) = mpsc::channel::<MappedBatch>(TRADE_BATCH_CHANNEL_CAPACITY);
    let stream_symbol = symbol.clone();
    let trade_backoff = Backoff::for_feed(TRADE_RECONNECT_SEED);
    let (connected_tx, mut connected_rx) = watch::channel(false);
    let reconnect = tokio::spawn(async move {
        run_trades_with_reconnect(
            HYPERLIQUID_WS_URL,
            &stream_symbol,
            &live_tx,
            &connected_tx,
            mapper,
            trade_backoff,
            crate::idle_timeout::idle_timeout(ProviderKind::Hyperliquid),
        )
        .await;
    });
    let day_coin = symbol.clone();
    let day_open = crate::day_reference::spawn_daily_open(tx.clone(), move |day_start, now| {
        let coin = day_coin.clone();
        async move {
            let (daily, url) = (
                quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS,
                HYPERLIQUID_WS_URL,
            );
            fetch_candle_history(url, &coin, CANDLE_INTERVAL_1D, daily, day_start, now)
                .await
                .map(|day| day.bars)
                .unwrap_or_default()
        }
    });
    // Candle history runs off this loop: see `spawn_ohlcv` for what awaiting it
    // in a command arm used to cost the live trade stream.
    let (ohlcv_tx, mut ohlcv_rx) = mpsc::channel::<OhlcvReply>(1);
    let mut feed = HyperliquidLoop {
        symbol,
        tx,
        book_tx,
        notice_tx,
        book_capture: None,
        ohlcv_tx,
        ohlcv_task: None,
        ever_connected: false,
        recovery_pending: true,
        resumed: false,
    };
    let recovery_timeout = tokio::time::sleep(STARTUP_RECOVERY_TIMEOUT);
    tokio::pin!(recovery_timeout);

    loop {
        let flow = tokio::select! {
            Some((interval_ms, bars, slice)) = ohlcv_rx.recv() => {
                feed.on_ohlcv_reply(interval_ms, bars, slice).await
            }
            maybe_batch = live_rx.recv() => match maybe_batch {
                Some(batch) => feed.on_batch(batch).await,
                None => ControlFlow::Break(()),
            },
            changed = connected_rx.changed() => match changed {
                Ok(()) => {
                    // Copied out first: the watch guard is not `Send` and must
                    // not be held across the notice send.
                    let connected = *connected_rx.borrow_and_update();
                    feed.on_link(connected).await
                }
                Err(_) => ControlFlow::Break(()),
            },
            () = &mut recovery_timeout, if feed.may_give_recovery_up() => feed.on_recovery_timeout().await,
            maybe_cmd = cmd_rx.recv() => feed.on_command(maybe_cmd).await,
        };
        if flow.is_break() {
            break;
        }
    }
    reconnect.abort();
    day_open.abort();
    let _ = reconnect.await;
    feed.shutdown().await;
}

/// One reply from a candle fetch: the bars of one window and where it sits.
/// One candle reply: the interval it was served at, its bars, its place in
/// the run.
type OhlcvReply = (
    i64,
    Vec<quantick_engine::Bar>,
    quantick_sources::ohlcv::OhlcvSlice,
);

/// The streaming loop's driver: the side-task handles, whether the startup
/// recovery batch is still owed, and the channels the plan's effects go out
/// on. What each command *means* is [`plan_command`]'s decision.
struct HyperliquidLoop {
    symbol: String,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    book_capture: Option<BookCaptureTask>,
    ohlcv_tx: mpsc::Sender<OhlcvReply>,
    ohlcv_task: Option<JoinHandle<()>>,
    ever_connected: bool,
    /// The first batch is the venue's recovery batch and resolves the UI's
    /// backfill; cleared by that batch or by the startup timeout.
    recovery_pending: bool,
    /// The chart kept its prints across a reconnect.
    resumed: bool,
}

impl HyperliquidLoop {
    /// Whether the startup timeout may stand in for the recovery batch. Not on
    /// a kept chart: it drops the overlap and marks the gap on the first batch
    /// it is handed, so an empty one would spend both.
    fn may_give_recovery_up(&self) -> bool {
        self.recovery_pending && !self.resumed
    }

    async fn on_ohlcv_reply(
        &mut self,
        interval_ms: i64,
        bars: Vec<quantick_engine::Bar>,
        slice: quantick_sources::ohlcv::OhlcvSlice,
    ) -> ControlFlow<()> {
        // Only the closing slice frees the slot: a run still walking backwards
        // through the span is one fetch, however many replies it makes.
        if ohlcv_reply_frees_slot(slice) {
            self.ohlcv_task = None;
        }
        let event = FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice,
        };
        send_or_break(&self.tx, event).await // UI gone
    }

    /// Put one venue batch on the tape, after the gaps where trades may be
    /// missing around it: how many is unknown.
    async fn on_batch(&mut self, batch: MappedBatch) -> ControlFlow<()> {
        let trades = batch.trades;
        for gap in batch.losses {
            let lost = FeedContinuity::unrecorded(gap);
            send_or_break(&self.tx, FeedEvent::Continuity(lost)).await?;
        }
        let is_recovery = self.recovery_pending;
        let count = trades.len();
        let event = classify_trade_batch(trades, &mut self.recovery_pending);
        if is_recovery {
            info!(
                target: "quantick::app",
                provider = "hyperliquid",
                symbol = self.symbol,
                count,
                "initial Hyperliquid websocket recovery ready"
            );
        }
        send_or_break(&self.tx, event).await
    }

    async fn on_link(&mut self, connected: bool) -> ControlFlow<()> {
        let notice = connection_notice(connected, &mut self.ever_connected, "Hyperliquid");
        send_or_break(&self.notice_tx, notice).await
    }

    async fn on_recovery_timeout(&mut self) -> ControlFlow<()> {
        self.recovery_pending = false;
        warn!(
            target: "quantick::app",
            provider = "hyperliquid",
            symbol = self.symbol,
            timeout_ms = STARTUP_RECOVERY_TIMEOUT.as_millis() as u64,
            action = "continue_live",
            "initial Hyperliquid websocket recovery timed out"
        );
        send_or_break(&self.tx, FeedEvent::Backfilled(Vec::new())).await
    }

    async fn on_command(&mut self, cmd: Option<FeedCommand>) -> ControlFlow<()> {
        let book = Slot::observe(self.book_capture.as_ref().map(|t| t.handle.is_finished()));
        let ohlcv = Slot::observe(self.ohlcv_task.as_ref().map(JoinHandle::is_finished));
        match plan_command(cmd, book, ohlcv) {
            CommandPlan::RefuseOhlcv {
                interval_ms,
                span_ms,
                before_ms,
            } => {
                // One fetch at a time; the in-flight one answers.
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HYPERLIQUID_OHLCV_ALREADY_RUNNING",
                    symbol = self.symbol,
                    requested_span_ms = span_ms,
                    requested_before_ms = before_ms.unwrap_or(0),
                    action = "answer_empty_and_let_the_running_one_finish",
                    "a candle fetch is already in flight; this one is refused, not queued"
                );
                // Refused, but *answered*. The caller marked itself pending and
                // put its spinner up before this command left, so a silent drop
                // leaves that spinner turning for the rest of the session and
                // the reach-back button disabled behind it — the same reason
                // `load_older` never returns silence either. `Refused` rather
                // than a short answer: nothing was fetched because nobody
                // looked, which is not a statement about the venue's record.
                // Straight to the UI: the reply channel holds one message and
                // only this loop empties it, so a send there could wait forever.
                // The running fetch keeps its slot.
                let refused = FeedEvent::OhlcvHistory {
                    interval_ms,
                    bars: Vec::new(),
                    slice: quantick_sources::ohlcv::OhlcvSlice::Refused,
                };
                send_or_break(&self.tx, refused).await?; // UI gone
            }
            CommandPlan::StartOhlcv {
                interval_ms,
                span_ms,
                slice_ms,
                before_ms,
            } => {
                self.ohlcv_task = Some(spawn_ohlcv(
                    self.symbol.clone(),
                    interval_ms,
                    span_ms,
                    slice_ms,
                    before_ms,
                    self.ohlcv_tx.clone(),
                ));
            }
            CommandPlan::LoadOlder { .. } => {
                // `recentTrades` is not pageable. Always acknowledge the
                // request so a stale UI command cannot leave a spinner.
                warn!(
                    target: "quantick::app",
                    provider = "hyperliquid",
                    symbol = self.symbol,
                    action = "report_no_history_paging",
                    "older Hyperliquid public trades are unavailable"
                );
                send_or_break(&self.tx, FeedEvent::HistoryPrepended(Vec::new())).await?;
            }
            CommandPlan::KeepBook { initial_generation } => info!(
                target: "quantick::app",
                provider = "hyperliquid",
                symbol = self.symbol,
                initial_generation,
                action = "keep_running",
                "book capture is already running"
            ),
            CommandPlan::ReplaceBook {
                initial_generation,
                stop_reason,
            } => {
                stop_book_capture(&mut self.book_capture, &self.symbol, stop_reason).await;
                self.book_capture = Some(start_book_capture(
                    &self.symbol,
                    initial_generation,
                    &self.book_tx,
                ));
            }
            CommandPlan::StopBook { reason } => {
                stop_book_capture(&mut self.book_capture, &self.symbol, reason).await;
            }
            CommandPlan::Resume(_) => self.resumed = true,
            CommandPlan::Ignore => {}
            CommandPlan::Shutdown => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    async fn shutdown(mut self) {
        // The candle socket is its own connection; close it with the feed
        // rather than leaving it to time out against a consumer that is gone.
        if let Some(task) = self.ohlcv_task.take() {
            task.abort();
        }
        stop_book_capture(&mut self.book_capture, &self.symbol, "feed_dropped").await;
    }
}

fn classify_trade_batch(trades: Vec<Trade>, recovery_pending: &mut bool) -> FeedEvent {
    if std::mem::take(recovery_pending) {
        FeedEvent::Backfilled(trades)
    } else {
        FeedEvent::LiveBatch(trades)
    }
}

struct BookCaptureTask {
    initial_generation: u64,
    handle: JoinHandle<()>,
}

fn start_book_capture(
    symbol: &str,
    initial_generation: u64,
    events: &mpsc::Sender<DepthEvent>,
) -> BookCaptureTask {
    let symbol = symbol.to_owned();
    let events = events.clone();
    let backoff = Backoff::for_feed(DEPTH_RECONNECT_SEED ^ initial_generation);
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "book_capture_started",
        provider = "hyperliquid",
        symbol,
        initial_generation,
        coverage_levels_per_side = HYPERLIQUID_LEVELS_PER_SIDE,
        action = "start",
        "starting Hyperliquid L2 capture"
    );
    let task_symbol = symbol.clone();
    let handle = tokio::spawn(async move {
        run_depth_with_reconnect(
            HYPERLIQUID_WS_URL,
            &task_symbol,
            &events,
            initial_generation,
            backoff,
        )
        .await;
    });
    BookCaptureTask {
        initial_generation,
        handle,
    }
}

/// Fetch `span_ms` of one-minute candles on a task of its own, delivering the
/// bars back to the feed loop through `reply`.
///
/// Off the loop deliberately. The fetch already opens its own socket, so it
/// never competed with the trade stream for bandwidth — but awaiting it in a
/// command arm stopped the loop from polling `live_rx`, which against a stalled
/// venue meant minutes of unread trades, a full channel, and a websocket read
/// loop stalled behind it.
///
/// Every outcome answers, including the ones that failed: the pane's loading
/// indicator keys on the reply, and a venue that refused is a reason to show an
/// empty pane, not a reason to leave one spinning. What went wrong is in the
/// log, where it can carry the detail a chart cannot.
fn spawn_ohlcv(
    symbol: String,
    interval_ms: i64,
    span_ms: i64,
    slice_ms: Option<i64>,
    before_ms: Option<i64>,
    reply: mpsc::Sender<OhlcvReply>,
) -> JoinHandle<()> {
    // Every interval asked for is served by its own `candleSnapshot` name, as
    // on Binance: a `1d` candle opens at 00:00 UTC, the engine's own day.
    let Some(candle_interval) = quantick_feed_hyperliquid::candle_interval_for(interval_ms) else {
        return answer_unsupported_interval("hyperliquid", symbol, interval_ms, reply);
    };
    tokio::spawn(async move {
        let symbol = symbol.as_str();
        // See the Binance twin: the live edge, or the instant a *load older*
        // wants the reply to end at.
        let now_ms = before_ms.unwrap_or_else(crate::clock::wall_clock_ms);
        let windows = crate::ohlcv_plan::plan(now_ms, span_ms, slice_ms);
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HYPERLIQUID_OHLCV_PLAN",
            symbol,
            requested_span_ms = span_ms,
            slice_ms = slice_ms.unwrap_or(0),
            windows = windows.len(),
            "candle history planned"
        );
        // Short or failed windows accumulate into the answer's completeness:
        // the trader is told the span is short if *any* part of it came up
        // short, never just the last window fetched.
        let mut complete = true;
        for window in windows {
            let bars = match fetch_candle_history(
                HYPERLIQUID_WS_URL,
                symbol,
                candle_interval,
                interval_ms,
                // A page of months or weeks reaches past 1970; no venue opens there.
                window.from_ms.max(0),
                window.to_ms,
            )
            .await
            {
                Ok(history) => {
                    if !history.complete {
                        warn!(
                            target: "quantick::app",
                            schema_version = 1_u8,
                            event_code = "HYPERLIQUID_OHLCV_PARTIAL",
                            symbol,
                            requested_span_ms = span_ms,
                            from_ms = window.from_ms,
                            to_ms = window.to_ms,
                            bars = history.bars.len(),
                            action = "answer_partial",
                            "candle history is short of the requested window"
                        );
                    }
                    complete &= history.complete;
                    history.bars
                }
                Err(error) => {
                    warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "HYPERLIQUID_OHLCV_FAILED",
                        symbol,
                        requested_span_ms = span_ms,
                        from_ms = window.from_ms,
                        to_ms = window.to_ms,
                        %error,
                        action = "answer_empty",
                        "could not fetch candle history"
                    );
                    // A failed window is the clearest "not the whole span"
                    // there is — and a reason to keep going, not to stop: the
                    // windows are independent, and one refused socket says
                    // nothing about the next.
                    complete = false;
                    Vec::new()
                }
            };
            let slice = if window.last {
                quantick_sources::ohlcv::OhlcvSlice::Last { complete }
            } else {
                quantick_sources::ohlcv::OhlcvSlice::More
            };
            // A closed channel means the feed loop is gone, which is not this
            // task's problem to report: it is already being reported there.
            // Stop fetching, though — nothing is listening for the rest.
            if reply.send((interval_ms, bars, slice)).await.is_err() {
                return;
            }
        }
    })
}

async fn stop_book_capture(task: &mut Option<BookCaptureTask>, symbol: &str, reason: &'static str) {
    let Some(task) = task.take() else {
        return;
    };
    let initial_generation = task.initial_generation;
    task.handle.abort();
    let join_result = task.handle.await;
    let outcome = if join_result
        .as_ref()
        .is_err_and(tokio::task::JoinError::is_cancelled)
    {
        "cancelled"
    } else if join_result.is_ok() {
        "finished"
    } else {
        "join_error"
    };
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "book_capture_stopped",
        provider = "hyperliquid",
        symbol,
        initial_generation,
        reason,
        outcome,
        action = "stop",
        "Hyperliquid book capture stopped"
    );
}

#[cfg(test)]
#[path = "hyperliquid_tests.rs"]
mod hyperliquid_tests;
