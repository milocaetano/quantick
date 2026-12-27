//! Binance backend for the feed bridge.
//!
//! A background thread runs a tokio runtime that reads recent history over REST
//! while the live stream starts, closes the hole between the two by trade id,
//! then streams live trades (with reconnect + gap detection). All of it
//! flows to the UI as [`FeedEvent`]s; the UI's [`FeedCommand`]s (e.g. "load older
//! history") are serviced between live trades.

use quantick_engine::invariant::Invariant;
use std::ops::ControlFlow;
use std::time::Duration;

use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tracing::{error, info, warn};

use quantick_engine::Trade;
use quantick_feed_binance::{
    BinanceHttp, BinanceKlineHttp, BinanceMarket, KLINE_INTERVAL_1D, MAX_PAGE_LIMIT, agg_trade_url,
    backfill_before_with_boundary, backfill_with_boundary,
    depth::{
        BinanceDepthHttp, DepthEvent, DepthSessionConfig, DepthSnapshotSource as _,
        MAX_DEPTH_LIMIT, run_depth_with_reconnect,
    },
    fetch_history, fetch_missing, run_with_reconnect,
};
use quantick_sources::reconnect::Backoff;
use quantick_sources::seams::ResumeSeam;
use quantick_sources::trade_admission::{RecentTradeIds, TradeAdmission};

use super::{FeedCommand, FeedHandle, connection_notice, initial_backfill_target};
use crate::venue_loop::{
    CommandPlan, Slot, answer_unsupported_interval, ohlcv_reply_frees_slot, plan_command,
    send_or_break,
};
use quantick_sources::config::FeedCapabilities;
use quantick_sources::config::ProviderKind;
use quantick_sources::feed_event::{FeedEvent, FeedNotice};

/// Default number of REST depth levels requested per side.
const DEFAULT_BOOK_DEPTH: u16 = 1_000;

/// Trades the chart opens on: nine request pages, 180 candles of 50 trades. Nine pages weigh 36 of the
/// 6,000 a minute Spot allows, and 180 of the 2,400 USD-M does.
const OPENING_PRINTS: usize = 9 * MAX_PAGE_LIMIT as usize;

/// Depth events are independent from the established trade channel.
const BOOK_EVENT_CHANNEL_CAPACITY: usize = 8_192;
const NOTICE_CHANNEL_CAPACITY: usize = 32;

/// Transport inputs kept separate so socket fixtures exercise the real host.
pub(crate) struct BinanceSource {
    pub http: BinanceHttp,
    pub url: String,
    pub backoff: Backoff,
    /// Read silence after which the trade socket is reconnected.
    pub idle_timeout: Duration,
}

/// Start the Binance feed for `symbol` on a background thread.
#[must_use]
pub fn spawn(symbol: &str) -> FeedHandle {
    spawn_market(symbol, BinanceMarket::Spot)
}

const fn provider_of(market: BinanceMarket) -> ProviderKind {
    match market {
        BinanceMarket::Spot => ProviderKind::Binance,
        BinanceMarket::UsdM => ProviderKind::BinanceFutures,
    }
}

/// Start an independent Spot or USD-M market session.
#[must_use]
pub fn spawn_market(symbol: &str, market: BinanceMarket) -> FeedHandle {
    let (tx, rx) = mpsc::channel(4096);
    let (book_tx, book_rx) = mpsc::channel(BOOK_EVENT_CHANNEL_CAPACITY);
    let (notice_tx, notice_rx) = mpsc::channel(NOTICE_CHANNEL_CAPACITY);
    let (cmd_tx, cmd_rx) = mpsc::channel(16);
    // Every aggTrade is an execution carrying its real size, and the venue
    // answers the same for every symbol it lists.
    let provider = provider_of(market);
    let (caps_tx, caps_rx) = watch::channel(provider.capabilities());
    let symbol = market.display_symbol(symbol);
    let source = BinanceSource {
        http: BinanceHttp::for_market(market),
        url: agg_trade_url(market.trade_ws_base(), &market.wire_symbol(&symbol)),
        // Fixed seed keeps a single desktop client's retry reproducible.
        backoff: Backoff::for_feed(0x9E37_79B9_7F4A_7C15),
        idle_timeout: crate::idle_timeout::idle_timeout(provider),
    };
    std::thread::Builder::new()
        .name("quantick-feed".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .invariant("build feed runtime");
            runtime.block_on(feed_task(
                symbol, tx, book_tx, notice_tx, caps_tx, cmd_rx, source,
            ));
        })
        .invariant("spawn feed thread");
    FeedHandle {
        events: rx,
        book_events: book_rx,
        notices: notice_rx,
        capabilities: caps_rx,
        // A web-socket venue stamps a trade and quantick reads it: there is no
        // hop between those two to attribute a delay to.
        latency: super::unsplit_latency(),
        commands: cmd_tx,
        replay: None,
    }
}

pub(crate) async fn feed_task(
    symbol: String,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    capabilities: watch::Sender<FeedCapabilities>,
    mut cmd_rx: mpsc::Receiver<FeedCommand>,
    source: BinanceSource,
) {
    let BinanceSource {
        http,
        url,
        backoff,
        idle_timeout,
    } = source;
    let market = http.market();
    // 1. The live stream starts beside the history pages and waits in its
    //    channel, so little or nothing trades unheard between the two.
    let (live_tx, mut live_rx) = mpsc::channel::<Trade>(4096);
    let (connected_tx, mut connected_rx) = watch::channel(false);
    let reconnect = tokio::spawn(async move {
        run_with_reconnect(&url, &live_tx, &connected_tx, backoff, idle_timeout).await;
    });

    // 2. Recent history, so the chart opens populated. Remember the earliest
    //    agg_id so we can page further back on demand.
    let mut continuity = crate::continuity::BinanceContinuity::default();
    let mut admission = RecentTradeIds::default();
    let ControlFlow::Continue((earliest_id, history_retention_limited)) =
        initial_backfill(&http, &symbol, &tx, &mut admission, &mut continuity).await
    else {
        reconnect.abort();
        return; // UI gone
    };
    if history_retention_limited {
        withdraw_paging(&capabilities, &symbol);
    }

    // 3. The loop below tags each live trade and, in the same select, services
    //    UI commands between trades.
    // Candle history runs off this loop, not inside it. A week is ~11
    // sequential pages and a trader paging back through a quarter asks for
    // thirteen such runs — seconds on a good day, far longer against a venue
    // that is throttling — and awaiting that in a command arm stops `live_rx`
    // from being polled for the duration: the trade channel fills, the
    // websocket read loop behind it stalls, and pongs stop going out. The task
    // sends its result back here and the loop keeps turning meanwhile.
    let (ohlcv_tx, mut ohlcv_rx) = mpsc::channel::<OhlcvReply>(1);
    let (older_retry, mut older_due) = mpsc::channel(1);
    let day_open = {
        let (klines, symbol) = (BinanceKlineHttp::for_market(market), symbol.clone());
        crate::day_reference::spawn_daily_open(tx.clone(), move |day_start, now| {
            let (klines, symbol) = (klines.clone(), symbol.clone());
            async move {
                let daily = quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS;
                let day = fetch_history(&klines, &symbol, KLINE_INTERVAL_1D, daily, day_start, now);
                day.await.bars
            }
        })
    };
    // The venue's own price precision, once a session: its PRICE_FILTER tick.
    let decimals = {
        let (depth, symbol, tx) = (
            BinanceDepthHttp::for_market(market),
            symbol.clone(),
            tx.clone(),
        );
        tokio::spawn(async move {
            if let Ok(Some(tick)) = depth.fetch_price_step(&symbol).await {
                let _ = tx
                    .send(FeedEvent::PriceDecimals(decimals_of_tick(tick)))
                    .await;
            }
        })
    };
    let mut feed = BinanceLoop {
        // Candles come off a different endpoint with a different paging rule,
        // so they get their own client rather than overloading the aggTrade one.
        klines: BinanceKlineHttp::for_market(market),
        http,
        symbol,
        tx,
        book_tx,
        notice_tx,
        capabilities,
        earliest_id,
        history_retention_limited,
        older_retry,
        snapshot_limit: initial_book_depth(),
        book_capture: None,
        ohlcv_tx,
        ohlcv_task: None,
        continuity,
        admission,
        ever_connected: false,
        opening: true,
    };

    loop {
        // Candle replies first: a command may answer into the same channel,
        // which holds one. Commands before trades: a kept chart's seam is known
        // before the first live print is judged against it.
        let flow = tokio::select! {
            biased;
            Some((interval_ms, bars, slice)) = ohlcv_rx.recv() => {
                feed.on_ohlcv_reply(interval_ms, bars, slice).await
            }
            maybe_cmd = cmd_rx.recv() => feed.on_command(maybe_cmd).await,
            changed = connected_rx.changed() => match changed {
                Ok(()) => {
                    // Copied out first: the watch guard is not `Send` and must
                    // not be held across the notice send.
                    let connected = *connected_rx.borrow_and_update();
                    feed.on_link(connected).await
                }
                Err(_) => ControlFlow::Break(()),
            },
            Some((count, attempt)) = older_due.recv() => feed.load_older(count, attempt).await,
            maybe_trade = live_rx.recv() => match maybe_trade {
                Some(trade) => feed.on_trade(trade).await,
                None => ControlFlow::Break(()), // stream ended
            },
        };
        if flow.is_break() {
            break;
        }
    }
    reconnect.abort();
    day_open.abort();
    decimals.abort();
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

/// Send the opening history, returning the earliest agg_id to page back from,
/// or `Break` when the UI is gone.
async fn initial_backfill(
    http: &BinanceHttp,
    symbol: &str,
    tx: &mpsc::Sender<FeedEvent>,
    admission: &mut RecentTradeIds,
    continuity: &mut crate::continuity::BinanceContinuity,
) -> ControlFlow<(), (Option<u64>, bool)> {
    let target = initial_backfill_target(OPENING_PRINTS);
    match backfill_with_boundary(http, symbol, target).await {
        Ok(batch) => {
            let retention_limited = batch.retention_limited;
            let trades = batch.trades;
            let earliest_id = trades.first().map(|t| t.agg_id);
            for trade in &trades {
                admission.observe(trade.agg_id);
                continuity.observe(trade);
            }
            info!(target: "quantick::app", symbol, count = trades.len(), target, "backfill ready");
            if tx.send(FeedEvent::Backfilled(trades)).await.is_err() {
                return ControlFlow::Break(()); // UI gone
            }
            ControlFlow::Continue((earliest_id, retention_limited))
        }
        Err(e) => {
            error!(target: "quantick::app", symbol, %e, "backfill failed; continuing to live only");
            // Still mark an empty boundary so the UI knows backfill is done.
            if tx.send(FeedEvent::Backfilled(Vec::new())).await.is_err() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue((None, false))
        }
    }
}

/// The streaming loop's driver: the side-task handles, the history cursor and
/// the channels the plan's effects go out on. What each command *means* is
/// [`plan_command`]'s decision; this only carries it out.
struct BinanceLoop {
    symbol: String,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    /// The session's capabilities as the tab reads them: paging is withdrawn
    /// here once the venue retains nothing older.
    capabilities: watch::Sender<FeedCapabilities>,
    http: BinanceHttp,
    klines: BinanceKlineHttp,
    /// Earliest agg_id held, the cursor *load older* pages back from.
    earliest_id: Option<u64>,
    /// The venue retains nothing older than `earliest_id`.
    history_retention_limited: bool,
    /// Brings back a *load older* the venue asked to wait with: its trade
    /// count and which attempt comes next.
    older_retry: mpsc::Sender<(usize, u32)>,
    snapshot_limit: u16,
    book_capture: Option<BookCaptureTask>,
    ohlcv_tx: mpsc::Sender<OhlcvReply>,
    ohlcv_task: Option<JoinHandle<()>>,
    continuity: crate::continuity::BinanceContinuity,
    admission: RecentTradeIds,
    ever_connected: bool,
    /// No live trade has followed the opening history yet.
    opening: bool,
}

impl BinanceLoop {
    async fn on_ohlcv_reply(
        &mut self,
        interval_ms: i64,
        bars: Vec<quantick_engine::Bar>,
        slice: quantick_sources::ohlcv::OhlcvSlice,
    ) -> ControlFlow<()> {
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

    /// Put one live execution on the tape unless the session already holds it
    /// or cannot tell.
    ///
    /// An execution a whole admission window behind the newest cannot be
    /// checked against what the chart already counted, so it stays off the
    /// tape: logged, and counted as a backwards id by the continuity event
    /// that goes out before admission. It raises no [`FeedNotice`] — the
    /// transport is up and the tape keeps moving, while every Attention is
    /// drawn as the chart not being fed and stands stall detection down.
    async fn on_trade(&mut self, trade: Trade) -> ControlFlow<()> {
        if self.opening {
            if !self.continuity.is_newer(&trade) {
                // The stream started before the history was read. This print is
                // held already, or older than the chart: *load older* reads it.
                return ControlFlow::Continue(());
            }
            self.opening = false;
            self.close_opening_hole(&trade).await?;
        }
        let admission = self.admission.observe(trade.agg_id);
        if let Some(event) = self.continuity.observe(&trade) {
            send_or_break(&self.tx, FeedEvent::Continuity(event)).await?;
        }
        match admission {
            TradeAdmission::Accept => {}
            TradeAdmission::Duplicate => return ControlFlow::Continue(()),
            TradeAdmission::TooOld => {
                warn!(target: "quantick::app", schema_version = 1_u8,
                    event_code = "BINANCE_TRADE_OUTSIDE_ADMISSION_WINDOW",
                    symbol = self.symbol, agg_id = trade.agg_id, action = "exclude",
                    "old execution not admitted: duplicate status cannot be verified");
                return ControlFlow::Continue(());
            }
        }
        send_or_break(&self.tx, FeedEvent::Live(trade)).await // UI gone
    }

    /// Fetch by id what traded between the opening history, or the kept chart
    /// when none came, and `next`, the first live trade past it. They reach
    /// the chart as history. What the venue does not return stays missing, and
    /// `next` marks it as a gap.
    async fn close_opening_hole(&mut self, next: &Trade) -> ControlFlow<()> {
        let missing = self.continuity.missing_before(next);
        let Some(missing) = missing.filter(|ids| ids.end - ids.start <= OPENING_PRINTS as u64)
        else {
            return ControlFlow::Continue(());
        };
        let trades = fetch_missing(&self.http, &self.symbol, missing.clone()).await;
        info!(target: "quantick::app", symbol = self.symbol, from = missing.start,
            to = missing.end, fetched = trades.len(), "opening hole read");
        for trade in &trades {
            self.admission.observe(trade.agg_id);
            if let Some(event) = self.continuity.observe(trade) {
                send_or_break(&self.tx, FeedEvent::Continuity(event)).await?;
            }
        }
        if trades.is_empty() {
            return ControlFlow::Continue(());
        }
        send_or_break(&self.tx, FeedEvent::Refilled(trades)).await
    }

    async fn on_link(&mut self, connected: bool) -> ControlFlow<()> {
        let notice = connection_notice(connected, &mut self.ever_connected, "Binance");
        send_or_break(&self.notice_tx, notice).await
    }

    /// Continue a chart kept across a reconnect.
    fn resume(&mut self, seam: ResumeSeam) {
        if let Some(last_id) = seam.last_id {
            self.continuity.resume_at(last_id, seam.last_ms);
        }
        if let Some(oldest_id) = seam.oldest_id {
            self.page_from(oldest_id);
        }
    }

    /// Page older from the chart's oldest print. This session's opening may
    /// start earlier, but the chart dropped that part as already covered. A
    /// boundary the opening met below the chart leaves trades to page there.
    fn page_from(&mut self, oldest_id: u64) {
        let opened_at = self.earliest_id.replace(oldest_id);
        if self.history_retention_limited && opened_at.is_some_and(|id| id < oldest_id) {
            self.history_retention_limited = false;
            self.capabilities.send_modify(|caps| {
                caps.history_paging = true;
                caps.history_boundary = None;
            });
        }
    }

    /// Fetch `count` trades older than the chart's oldest and send them to the
    /// UI, moving the cursor back to where they start.
    ///
    /// Every call answers the UI with exactly one [`FeedEvent::HistoryPrepended`]
    /// — empty when nothing older exists or the fetch failed — mirroring how a
    /// failed initial backfill still sends an empty [`FeedEvent::Backfilled`].
    /// The UI keys its loading indicator on that reply, so a silent no-answer
    /// would leave a spinner running forever. While the venue asks for a short
    /// silence the answer waits it out, off this loop: an empty page then would
    /// tell a history run there is nothing older.
    ///
    /// Neither the boundary nor a failed fetch is the feed going offline, so
    /// neither raises a [`FeedNotice`]: the boundary withdraws paging before the
    /// page goes out, so the run judging it ends on the venue having nothing
    /// older, and a failure is logged and answered with an empty page, as
    /// Hyperliquid answers every request.
    async fn load_older(&mut self, count: usize, attempt: u32) -> ControlFlow<()> {
        let symbol = &self.symbol;
        let older = match self.earliest_id {
            // Paging is already withdrawn; a request queued before that is
            // answered without another HTTP request.
            _ if self.history_retention_limited => Vec::new(),
            None => {
                warn!(target: "quantick::app", "load older ignored: no history to page back from");
                Vec::new()
            }
            Some(before) => {
                match backfill_before_with_boundary(&self.http, symbol, before, count).await {
                    Ok(batch) => {
                        if let Some(first) = batch.trades.first() {
                            self.earliest_id = Some(first.agg_id);
                        }
                        self.history_retention_limited = batch.retention_limited;
                        if batch.retention_limited {
                            withdraw_paging(&self.capabilities, symbol);
                        }
                        info!(target: "quantick::app", symbol, count = batch.trades.len(),
                            retention_limited = batch.retention_limited, "older history ready");
                        batch.trades
                    }
                    Err(error) => {
                        if let Some(wait) = error.retry_wait(attempt) {
                            let retry = self.older_retry.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(wait).await;
                                let _ = retry.send((count, attempt + 1)).await;
                            });
                            return ControlFlow::Continue(());
                        }
                        error!(target: "quantick::app", schema_version = 1_u8,
                            event_code = "BINANCE_HISTORY_FETCH_FAILED", symbol, %error,
                            action = "answer_empty", "load older failed");
                        Vec::new()
                    }
                }
            }
        };
        send_or_break(&self.tx, FeedEvent::HistoryPrepended(older)).await // UI gone
    }

    async fn on_command(&mut self, cmd: Option<FeedCommand>) -> ControlFlow<()> {
        let book = Slot::observe(self.book_capture.as_ref().map(|t| t.handle.is_finished()));
        let ohlcv = Slot::observe(self.ohlcv_task.as_ref().map(JoinHandle::is_finished));
        match plan_command(cmd, book, ohlcv) {
            CommandPlan::LoadOlder { count } => {
                self.load_older(count, 1).await?;
            }
            CommandPlan::RefuseOhlcv {
                interval_ms,
                span_ms,
                before_ms,
            } => {
                // One fetch at a time: the venue's rate budget is shared, and
                // the in-flight one already answers.
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "BINANCE_OHLCV_ALREADY_RUNNING",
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
                    self.klines.clone(),
                    self.symbol.clone(),
                    interval_ms,
                    span_ms,
                    slice_ms,
                    before_ms,
                    self.ohlcv_tx.clone(),
                ));
            }
            CommandPlan::KeepBook { initial_generation } => info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "book_capture_enable_ignored",
                provider = "binance",
                symbol = self.symbol.as_str(),
                initial_generation,
                snapshot_limit = self.snapshot_limit,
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
                    self.http.market(),
                    initial_generation,
                    self.snapshot_limit,
                    &self.book_tx,
                ));
            }
            CommandPlan::StopBook { reason } => {
                stop_book_capture(&mut self.book_capture, &self.symbol, reason).await;
            }
            CommandPlan::Resume(seam) => self.resume(seam),
            CommandPlan::Ignore => {}
            // UI dropped the command sender: it's gone.
            CommandPlan::Shutdown => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    async fn shutdown(mut self) {
        // A candle fetch can be 130 requests deep when the feed goes away;
        // nobody is left to read its answer.
        if let Some(task) = self.ohlcv_task.take() {
            task.abort();
        }
        stop_book_capture(&mut self.book_capture, &self.symbol, "feed_dropped").await;
    }
}

/// A running depth capture plus the epoch assigned by its controller.
struct BookCaptureTask {
    initial_generation: u64,
    handle: JoinHandle<()>,
}

/// Start one independently cancellable depth reconnect loop.
fn start_book_capture(
    symbol: &str,
    market: BinanceMarket,
    initial_generation: u64,
    snapshot_limit: u16,
    events: &mpsc::Sender<DepthEvent>,
) -> BookCaptureTask {
    let symbol = symbol.to_string();
    let events = events.clone();
    let source = BinanceDepthHttp::for_market(market);
    let config = DepthSessionConfig {
        market,
        snapshot_limit,
        initial_generation,
        idle_timeout: crate::idle_timeout::idle_timeout(provider_of(market)),
        ..DepthSessionConfig::default()
    };
    // Keep retry jitter reproducible while giving replacement generations a
    // different deterministic sequence.
    let backoff = Backoff::for_feed(0xD1B5_4A32_D192_ED03 ^ initial_generation);
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "book_capture_started",
        provider = "binance",
        symbol = symbol.as_str(),
        initial_generation,
        snapshot_limit,
        action = "start",
        "starting synchronized Binance book capture"
    );
    let handle = tokio::spawn(async move {
        run_depth_with_reconnect(
            market.depth_ws_base(),
            &symbol,
            &source,
            &events,
            config,
            backoff,
        )
        .await;
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "book_capture_task_finished",
            provider = "binance",
            symbol = symbol.as_str(),
            initial_generation,
            snapshot_limit,
            action = "stop",
            "Binance book capture task finished"
        );
    });
    BookCaptureTask {
        initial_generation,
        handle,
    }
}

/// Abort and reap the active depth task, if any.
async fn stop_book_capture(task: &mut Option<BookCaptureTask>, symbol: &str, reason: &'static str) {
    let Some(task) = task.take() else {
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "book_capture_stop_ignored",
            provider = "binance",
            symbol,
            reason,
            action = "already_stopped",
            "book capture stop requested with no active task"
        );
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
        provider = "binance",
        symbol,
        initial_generation,
        reason,
        outcome,
        action = "stop",
        "Binance book capture stopped"
    );
}

/// The initial REST depth the application's launch composition configured.
static INITIAL_BOOK_DEPTH: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

/// Set the initial REST depth level count, once, from the operator's
/// `QUANTICK_BOOK_DEPTH`. The application's composition root reads the
/// variable and hands the raw value in; this crate reads no environment.
/// Unset, or never configured, means [`DEFAULT_BOOK_DEPTH`].
pub(crate) fn configure_initial_book_depth(raw: Option<&str>) {
    let _ = INITIAL_BOOK_DEPTH.set(parse_book_depth(raw));
}

/// Initial REST depth level count; see [`configure_initial_book_depth`].
fn initial_book_depth() -> u16 {
    INITIAL_BOOK_DEPTH
        .get()
        .copied()
        .unwrap_or(DEFAULT_BOOK_DEPTH)
}

fn parse_book_depth(raw: Option<&str>) -> u16 {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .map(|value| value.clamp(1, usize::from(MAX_DEPTH_LIMIT)) as u16)
        .unwrap_or(DEFAULT_BOOK_DEPTH)
}

/// Fetch `span_ms` of one-minute candles on a task of its own, delivering the
/// bars back to the feed loop through `reply` — in one message, or in a run of
/// them from the newest window backwards when `slice_ms` asks for slices.
///
/// Off the loop deliberately: this is the one command whose work is measured in
/// seconds rather than milliseconds, and the loop it was called from is the one
/// draining live trades. See where it is spawned for what awaiting it inline
/// used to cost.
///
/// A short answer is still an answer: the pane's loading indicator keys on the
/// closing reply, so a fetch that ran out of rate budget resolves it with what
/// it collected rather than leaving the pane waiting on a venue that has
/// stopped talking. That is also why a failed window does not abandon the run:
/// the remaining windows are still attempted and the closing slice reports the
/// whole answer as short. How much arrived is in the `BINANCE_OHLCV_*` log
/// events.
fn spawn_ohlcv(
    klines: BinanceKlineHttp,
    symbol: String,
    interval_ms: i64,
    span_ms: i64,
    slice_ms: Option<i64>,
    before_ms: Option<i64>,
    reply: mpsc::Sender<OhlcvReply>,
) -> JoinHandle<()> {
    // Every interval asked for is served by its own kline name: `1d` opens at
    // 00:00 UTC, the engine's own day, `1w` on Monday and `1M` on the 1st, as
    // the engine's buckets do.
    let Some(kline_interval) = quantick_feed_binance::kline_interval_for(interval_ms) else {
        return answer_unsupported_interval("binance", symbol, interval_ms, reply);
    };
    tokio::spawn(async move {
        // The right-hand edge of everything this request covers: the live edge
        // for the opening fetch, and the millisecond before the oldest candle
        // held for a *load older*. The plan needs no other change to reach
        // further back — it always cut a span ending at a caller-supplied
        // instant, and the wall clock was only ever the instant that mattered.
        let now_ms = before_ms.unwrap_or_else(crate::clock::wall_clock_ms);
        let windows = crate::ohlcv_plan::plan(now_ms, span_ms, slice_ms);
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BINANCE_OHLCV_PLAN",
            symbol,
            requested_span_ms = span_ms,
            interval_ms,
            slice_ms = slice_ms.unwrap_or(0),
            windows = windows.len(),
            "candle history planned"
        );
        // Short windows accumulate into the answer's completeness: the trader
        // is told the span is short if *any* part of it came up short, never
        // just the last one fetched.
        let mut complete = true;
        for window in windows {
            let history = fetch_history(
                &klines,
                &symbol,
                kline_interval,
                interval_ms,
                // A page of months or weeks reaches past 1970; no venue opens there.
                window.from_ms.max(0),
                window.to_ms,
            )
            .await;
            complete &= history.complete;
            if !history.complete {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "BINANCE_OHLCV_PARTIAL",
                    symbol,
                    requested_span_ms = span_ms,
                    from_ms = window.from_ms,
                    to_ms = window.to_ms,
                    bars = history.bars.len(),
                    action = "answer_partial",
                    "candle history is short of the requested window"
                );
            }
            let slice = if window.last {
                quantick_sources::ohlcv::OhlcvSlice::Last { complete }
            } else {
                quantick_sources::ohlcv::OhlcvSlice::More
            };
            // A closed channel means the feed loop is gone, which is not this
            // task's problem to report: it is already being reported there.
            // Stop fetching, though — nothing is listening for the rest.
            if reply
                .send((interval_ms, history.bars, slice))
                .await
                .is_err()
            {
                return;
            }
        }
    })
}

/// The venue retains no executions older than the chart holds — USD-M keeps
/// the recent 48 hours — so *load older* has nothing left to fetch. Withdrawn
/// the way MetaTrader withdraws it at the terminal's oldest tick: never offer
/// what nothing can back.
fn withdraw_paging(capabilities: &watch::Sender<FeedCapabilities>, symbol: &str) {
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "BINANCE_HISTORY_RETENTION_REACHED",
        symbol,
        action = "withdraw_paging",
        "the venue retains no older executions (USD-M keeps the recent 48 hours)"
    );
    capabilities.send_modify(|caps| {
        caps.history_paging = false;
        caps.history_boundary = Some(quantick_sources::config::HistoryBoundary::VenueRetention);
    });
}

/// The decimals a price tick is written in: `0.01000000` is two.
fn decimals_of_tick(tick: rust_decimal::Decimal) -> u32 {
    tick.normalize().scale()
}

#[cfg(test)]
#[path = "binance_tests.rs"]
mod binance_tests;
