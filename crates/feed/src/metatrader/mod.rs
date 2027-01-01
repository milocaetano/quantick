//! MetaTrader 5 backend: the local QuantickBridge listener → [`FeedEvent`]s.
//!
//! MT5 has no public REST/WebSocket API, so the roles invert versus a public venue:
//! `quantick-feed-mt5` listens on a local TCP port and the QuantickBridge EA
//! (running inside the logged-in terminal, see `plugins/metatrader/bridge/README.md`) dials
//! out and streams ticks. No credentials exist anywhere in this path.
//!
//! Translation to the UI contract, honestly:
//!
//! - An **empty [`FeedEvent::Backfilled`] is sent immediately** — MT5 has no
//!   fetch-on-demand history, so the "initial backfill" resolves at once and
//!   the chart opens honestly empty ("connecting to WIN$N …") until the
//!   bridge connects.
//! - The bridge's backfill block (recent `CopyTicks` history) arrives as
//!   [`FeedEvent::HistoryPrepended`] — but only while no trade has been
//!   forwarded yet; after that, recovered history is forwarded as live to
//!   keep the retained stream ordered (logged as such, never silent).
//! - **A reconnect refills its hole**: the bridge re-sends its session's
//!   newest slice on every connection, and a chart that already holds prints
//!   is missing everything between its last one and that slice. The feed
//!   asks for it — opening slices, then `load_older` pages — holds the live
//!   tape behind it and releases both in time order, deduplicating the old
//!   seam by count at its millisecond since synthetic ids restart (see
//!   `metatrader/gap_fill.rs`). What the bridge cannot reach stays a marked
//!   gap with its reason, never silent space.
//! - **"Load older" works when the bridge says it does.** The transport is
//!   push-only for everything the terminal volunteers, and the one exception is
//!   this: a bridge whose hello declares `history_paging` reads its socket, so
//!   a request crosses it and a block of older ticks comes back. A bridge that
//!   does not declare it is never written to — an unread request would fill its
//!   receive buffer and, in the Expert Advisor, block the terminal thread that
//!   sends ticks. Either way the request is answered exactly once (an empty
//!   prepend when there is nothing to send), so the UI's loader always
//!   resolves.
//! - **Order-book capture is supported** when the bridge declares a Depth of
//!   Market. The terminal republishes a complete DOM image on every change and
//!   `quantick-feed-mt5` diffs those into the same snapshot-plus-delta stream
//!   other venues produce, so the heatmap runs on one shared pipeline. Capture is
//!   a switch on the running session rather than a task to start and stop: the
//!   book shares one socket with ticks, and MQL5 offers no back-channel to ask
//!   the terminal to stop sending it.
//!
//! Synthetic ids caveat: `agg_id` restarts at 1 on every bridge session, so
//! ids may repeat across reconnects within one chart lifetime. Bars are built
//! from trade order, not ids, so the chart is unaffected; anything keying on
//! `agg_id` across sessions must not, and this is the place that documents it.

use quantick_engine::invariant::Invariant;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use std::ops::ControlFlow;

use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

#[cfg(any(test, feature = "harness"))]
use quantick_feed_mt5::LatencyHop;
use quantick_feed_mt5::{
    BookCaptureSwitch, HistoryPager, LatencySample, Mt5Error, Mt5Event, Mt5Status, ServerConfig,
    SideMode, TapeKind, loopback_addrs, run_bridge_server,
};

use quantick_sources::config::{
    BackfillStop, FeedCapabilities, MetaTraderSettings, Mt5Endpoint, Mt5SideSource,
};
use quantick_sources::timing::FeedLatency;

use super::mt5_bridge::{NoticeLatch, Supervision, supervise};
use super::{FeedCommand, FeedHandle};
use quantick_orderbook::DepthEvent;
use quantick_sources::feed_event::{FeedEvent, FeedNotice};

mod commands;
mod gap_fill;
mod latency;
mod ledger;
mod listener;
#[cfg(test)]
mod reconnect_fill_tests;
mod refill;
mod report;
#[cfg(test)]
mod tests;
use gap_fill::{GapFill, RefillLimits};
use ledger::{CandleShelf, HistoryBlock, OpeningSlice, TapeLedger, Trimmed};
use listener::{AfterExit, Listener, ListenerExit};
use refill::RefillDeadline;

use commands::{
    Held, RequestOutcome, answer_command, idle_serve_commands, request_older_history,
    serve_commands_for,
};
pub use latency::forced_latency_split;
use latency::neutral_latency;
use report::{bind_failure_notice, log_status, not_local_notice, session_capabilities};

#[cfg(any(test, feature = "harness"))]
quantick_operability::declare_hooks![
    /// `=<arrival>,<source>,<transport>,<hop>`: a **late tape that knows who is late**: the status
    /// bar's tape cell replaces the word `arrival` with the guilty hop's name (`MT5 18112 ms`) and
    /// the hover carries the numbers behind it. Milliseconds and one word, e.g.
    /// `18112,17980,132,MT5`. The hop must be a name the feed can really report — `MT5` or
    /// `quantick`, resolved through `LatencyHop::ALL` — so a capture can never claim a state the
    /// system has no way to produce. The name only shows above `HIGH_LAG_MS` (5 s), so a value
    /// under that photographs the healthy cell instead. It drives the readout through the feed's
    /// own latency port and **forges no measurement**: `Tab::trade_arrival_ms`,
    /// `APP_HIGH_TRADE_LAG` and the control feed scope are untouched, so a capture run's logs stay
    /// distinguishable from a real outage. The state it draws exists only while a real venue is
    /// running badly — no setting reaches it and no recording has it, since a replay has no chain
    /// to attribute — so without this hook the cell, its hop name and its whole hover breakdown are
    /// invisible to anything but a human waiting for a bad day. A malformed value is logged
    /// (`FAKE_LATENCY_SPLIT_REJECTED`, which lists the names it would have accepted) and ignored,
    /// never silently defaulted: a typo must not photograph the wrong state and call it a pass
    "QUANTICK_FAKE_LATENCY_SPLIT"
];

/// Depth events are independent from the established trade channel. Sized like
/// a plugin's book channel: a B3 book republishes far faster than the UI drains,
/// and this absorbs bursts without either dropping deltas or stalling trades.
const BOOK_EVENT_CHANNEL_CAPACITY: usize = 8_192;

/// Capacity of the notice channel. Notices are rare (one per connection
/// transition) and the UI drains every frame; this only has to outlast a
/// burst of bridge output arriving while the chart is busy.
const NOTICE_CHANNEL_CAPACITY: usize = 32;

/// Gap between attempts to bind a listen port that refused to open.
///
/// A taken port is not a verdict, it is a moment: the holder is usually a tab
/// being torn down, a quantick instance being closed, or a stale process the
/// user is about to kill. Retrying is what turns "restart the tab once the
/// port frees" into "the chart comes back on its own". Local binds cost
/// microseconds, so the interval only decides how quickly recovery is noticed.
const BIND_RETRY: Duration = Duration::from_secs(2);

/// Start the MetaTrader feed for `symbol`: listen for the bridge on the
/// configured address and translate its stream into [`FeedEvent`]s.
///
/// `clock_cache_dir` is where an autostarted bridge remembers the broker's
/// measured clock offset — the trader's own files directory, handed in by the
/// application rather than located here (see
/// [`mt5_bridge::clock_cache_path`](crate::mt5_bridge::clock_cache_path)).
#[must_use]
pub fn spawn(
    symbol: &str,
    settings: &MetaTraderSettings,
    clock_cache_dir: Option<PathBuf>,
) -> FeedHandle {
    spawn_holding(symbol, settings, clock_cache_dir, RefillLimits::POLICY)
}

/// [`spawn`], with how long a reconnect refill may hold the live tape named
/// rather than the policy's: a test cannot wait the real limits out.
fn spawn_holding(
    symbol: &str,
    settings: &MetaTraderSettings,
    clock_cache_dir: Option<PathBuf>,
    refill_limits: RefillLimits,
) -> FeedHandle {
    let (tx, rx) = mpsc::channel(4096);
    let (book_tx, book_rx) = mpsc::channel::<DepthEvent>(BOOK_EVENT_CHANNEL_CAPACITY);
    let (notice_tx, notice_rx) = mpsc::channel::<FeedNotice>(NOTICE_CHANNEL_CAPACITY);
    let (cmd_tx, cmd_rx) = mpsc::channel(16);
    // Until a bridge says hello, the provider's own answer stands: this
    // terminal usually streams an exchange contract with a book and a tape,
    // and the session narrows that the moment it knows better.
    let (caps_tx, caps_rx) = watch::channel(quantick_sources::config::starting_capabilities(
        quantick_sources::config::METATRADER,
    ));
    // Nothing measured yet. The chart shows the end-to-end figure alone until
    // the first sample arrives, rather than a breakdown of zeros.
    let (latency_tx, latency_rx) = watch::channel::<Option<FeedLatency>>(None);
    let symbol = symbol.to_string();
    let settings = settings.clone();
    std::thread::Builder::new()
        .name("quantick-feed-mt5".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .invariant("build feed runtime");
            runtime.block_on(feed_task(
                symbol,
                settings,
                clock_cache_dir,
                refill_limits,
                tx,
                book_tx,
                notice_tx,
                caps_tx,
                latency_tx,
                cmd_rx,
            ));
        })
        .invariant("spawn mt5 feed thread");
    FeedHandle {
        events: rx,
        book_events: book_rx,
        notices: notice_rx,
        capabilities: caps_rx,
        latency: latency_rx,
        commands: cmd_tx,
        replay: None,
    }
}

#[allow(clippy::too_many_arguments)]
async fn feed_task(
    symbol: String,
    settings: MetaTraderSettings,
    clock_cache_dir: Option<PathBuf>,
    refill_limits: RefillLimits,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    caps_tx: watch::Sender<FeedCapabilities>,
    latency_tx: watch::Sender<Option<FeedLatency>>,
    mut cmd_rx: mpsc::Receiver<FeedCommand>,
) {
    // Resolve the UI's initial history load immediately: there is no
    // fetch-on-demand history on MT5. Bridge history arrives as a prepend.
    if tx.send(FeedEvent::Backfilled(Vec::new())).await.is_err() {
        return; // UI gone
    }

    // One port carries one symbol, so where this feed listens is a question
    // about *this* symbol. Resolved once here and handed to both the listener
    // and the autostarted bridge, which is what keeps the two agreeing.
    let endpoint = settings.endpoint_for(&symbol);
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MT5_ENDPOINT_RESOLVED",
        symbol = %symbol,
        listen_addr = %endpoint.listen_addr,
        from_ports_map = endpoint.from_ports_map,
        "resolved this symbol's bridge port"
    );

    let mut server_cfg = ServerConfig::new(symbol.clone());
    server_cfg.listen_addr = endpoint.listen_addr.clone();
    server_cfg.side_mode = match settings.side_source {
        Mt5SideSource::TickRule => SideMode::TickRule,
        Mt5SideSource::Flags => SideMode::Flags,
    };

    // Selecting a MetaTrader feed is one action; starting a bridge by hand
    // afterwards was the second one this removes. The supervisor holds off
    // until it is sure nobody else is already feeding us.
    let bridge_connected = Arc::new(AtomicBool::new(false));
    let latch = Arc::new(NoticeLatch::default());
    // No bridge is started toward an address the listener is going to refuse.
    let local = loopback_addrs(&endpoint.listen_addr).await.is_ok();
    let autostart = (settings.bridge_autostart && local).then(|| {
        tokio::spawn(supervise(
            settings.clone(),
            Supervision {
                symbol: symbol.clone(),
                endpoint: endpoint.clone(),
                connected: Arc::clone(&bridge_connected),
                notices: notice_tx.clone(),
                latch: Arc::clone(&latch),
                clock_cache_dir,
            },
        ))
    });
    if !settings.bridge_autostart && local {
        // Nothing is coming unless the user brings it: say so rather than
        // leaving an empty chart to be interpreted.
        let _ = notice_tx
            .send(FeedNotice::working(format!(
                "waiting for a MetaTrader bridge on {}",
                endpoint.listen_addr
            )))
            .await;
    }

    // The switch lives on this side of the server task so UI commands can flip
    // depth capture without disturbing the bridge session or the trade stream.
    let book_capture = BookCaptureSwitch::new();
    server_cfg.book_capture = book_capture.clone();
    // Same arrangement for the back-channel: held here, read by whichever
    // session is running. A pager that lived inside the session would be
    // recreated on every reconnect, and the click that arrived during one would
    // have nowhere to land.
    let history_pager = HistoryPager::new();
    server_cfg.history_pager = history_pager.clone();

    let mut feed = Mt5Feed {
        symbol,
        endpoint,
        listen_setting: settings.listen_addr.clone(),
        tx,
        book_tx,
        notice_tx,
        caps_tx,
        latency_tx,
        bridge_connected,
        book_capture,
        history_pager,
        tape: TapeLedger::default(),
        latch,
        refill: None,
        stray_refill_page: false,
        refill_deadline: None,
        refill_notice: None,
        refill_limits,
        candles: CandleShelf::default(),
        listener: Listener::default(),
        settled: false,
    };
    let (mt5_tx, mut mt5_rx) = mpsc::channel::<Mt5Event>(4096);
    let mut server = tokio::spawn(run_bridge_server(server_cfg.clone(), mt5_tx));

    loop {
        match next_input(&mut cmd_rx, &mut mt5_rx, feed.refill_deadline).await {
            Input::Event(maybe_event) => {
                let flow = match maybe_event {
                    Some(event) => feed.on_event(event).await,
                    // The server ended: a bind failure (retry it — ports free
                    // themselves when the holder goes away), a fatal crash, or
                    // shutdown. Whatever happens, UI commands keep being served
                    // so no loader hangs on a dead feed.
                    None => match feed.on_listener_ended(&mut server, &mut cmd_rx).await {
                        Relisten::Rebind => {
                            let (mt5_tx, new_rx) = mpsc::channel::<Mt5Event>(4096);
                            mt5_rx = new_rx;
                            server = tokio::spawn(run_bridge_server(server_cfg.clone(), mt5_tx));
                            EventFlow::Handled
                        }
                        Relisten::Dead => return,
                        Relisten::UiGone => EventFlow::UiGone,
                    },
                };
                match flow {
                    EventFlow::Handled if feed.tx.is_closed() => break,
                    EventFlow::Handled | EventFlow::Skipped => {}
                    EventFlow::UiGone => break,
                }
            }
            Input::Command(maybe_cmd) => {
                if feed.on_command(maybe_cmd).await.is_break() {
                    break;
                }
            }
            // The live tape is held behind a refill for a bounded time only.
            Input::RefillDeadline => {
                if let EventFlow::UiGone = feed.on_refill_deadline().await {
                    break;
                }
            }
        }
    }
    server.abort();
    // Dropping the supervisor's task drops the child handle, and the child was
    // spawned with kill-on-drop: a bridge quantick started never outlives the
    // feed that wanted it.
    if let Some(autostart) = autostart {
        autostart.abort();
    }
}

/// What the feed loop acts on next.
enum Input {
    /// `None`: the UI dropped the command sender.
    Command(Option<FeedCommand>),
    /// `None`: the listener task ended.
    Event(Option<Mt5Event>),
    RefillDeadline,
}

/// Wait for the loop's next input. A waiting command goes first: a respawned
/// feed is told the chart's seam right after it starts, and prints read before
/// that seam are charted twice.
async fn next_input(
    cmd_rx: &mut mpsc::Receiver<FeedCommand>,
    mt5_rx: &mut mpsc::Receiver<Mt5Event>,
    deadline: Option<RefillDeadline>,
) -> Input {
    let bridge = async {
        let due = deadline.map_or_else(tokio::time::Instant::now, |deadline| deadline.at);
        tokio::select! {
            event = mt5_rx.recv() => Input::Event(event),
            () = tokio::time::sleep_until(due), if deadline.is_some() => Input::RefillDeadline,
        }
    };
    tokio::select! {
        biased;
        command = cmd_rx.recv() => Input::Command(command),
        input = bridge => input,
    }
}

/// What the loop does after one bridge event.
enum EventFlow {
    /// Handled; stop if the UI has gone meanwhile.
    Handled,
    /// Nothing was sent (an empty or already-held block); keep going.
    Skipped,
    /// A send failed: the UI is gone.
    UiGone,
}

/// What the loop does after the listener task ended.
enum Relisten {
    /// The retry gap passed; bind the port again.
    Rebind,
    /// Nothing will listen again, and the commands were served until the UI
    /// went away: the feed task is over.
    Dead,
    /// The UI went away first.
    UiGone,
}

/// The candle block a bridge session pushed, waiting to be asked for.
struct OhlcvBlock {
    interval_ms: i64,
    bars: Vec<quantick_engine::Bar>,
    /// Whether the bridge delivered the whole span it was asked for.
    complete: bool,
}

/// The MetaTrader feed's driver: the channels out, the switches shared with
/// the listener, and the pure state it steps — [`TapeLedger`] for what reaches
/// the chart, [`CandleShelf`] for the pushed candle block, [`Listener`] for the
/// listener's lifecycle. Each `on_*` method takes one input, asks the state
/// what it means, and carries that out.
struct Mt5Feed {
    symbol: String,
    endpoint: Mt5Endpoint,
    /// `[metatrader] listen_addr` as written, for the refusal that names it.
    listen_setting: String,
    tx: mpsc::Sender<FeedEvent>,
    book_tx: mpsc::Sender<DepthEvent>,
    notice_tx: mpsc::Sender<FeedNotice>,
    caps_tx: watch::Sender<FeedCapabilities>,
    latency_tx: watch::Sender<Option<FeedLatency>>,
    /// Whether a bridge is feeding us right now; read by the supervisor.
    bridge_connected: Arc<AtomicBool>,
    book_capture: BookCaptureSwitch,
    history_pager: HistoryPager,
    tape: TapeLedger,
    /// What this feed and its bridge supervisor both know about the notice
    /// on the tab.
    latch: Arc<NoticeLatch>,
    /// The refill of a reconnect hole, while one runs (see `gap_fill.rs`).
    refill: Option<GapFill>,
    /// A refill finished with its last page still on the wire: drop it.
    stray_refill_page: bool,
    /// When the running refill must let the live tape go.
    refill_deadline: Option<RefillDeadline>,
    /// The latch's attention count when the running refill put its notice
    /// up; `None` when it put none up.
    refill_notice: Option<u64>,
    /// How long a refill may hold the live tape.
    refill_limits: RefillLimits,
    candles: CandleShelf,
    listener: Listener,
    /// A settlement reference went out and nothing has withdrawn it since.
    settled: bool,
}

impl Mt5Feed {
    async fn send(&self, event: FeedEvent) -> EventFlow {
        if self.tx.send(event).await.is_err() {
            EventFlow::UiGone
        } else {
            EventFlow::Handled
        }
    }

    async fn on_event(&mut self, event: Mt5Event) -> EventFlow {
        match event {
            Mt5Event::Status(status) => self.on_status(status).await,
            Mt5Event::Backfilled(batch) => self.on_history_block(batch).await,
            Mt5Event::OpeningPage { trades, remaining } => {
                self.on_opening_slice(trades, remaining).await
            }
            Mt5Event::HistoryPage {
                trades,
                exhausted,
                scanned_to_utc_ms,
            } => {
                self.on_history_page(trades, exhausted, scanned_to_utc_ms)
                    .await
            }
            Mt5Event::Depth(event) => {
                // Backpressure rather than dropping: after the opening snapshot
                // every event is an absolute delta, and a dropped one
                // desynchronizes the book until the next generation. A full
                // buffer means the UI is stalled, and the trade stream is
                // buffered too.
                if self.book_tx.send(event).await.is_err() {
                    return EventFlow::UiGone;
                }
                EventFlow::Handled
            }
            Mt5Event::SessionBusy {
                peer,
                peer_symbol,
                diagnosis,
                advice,
            } => {
                self.on_session_busy(&peer, peer_symbol.as_deref(), diagnosis, advice);
                EventFlow::Handled
            }
            Mt5Event::Rates {
                interval_ms,
                bars,
                partial,
            } => {
                self.on_rates(interval_ms, bars, partial);
                EventFlow::Handled
            }
            Mt5Event::Latency(sample) => {
                // A current reading, not an event: `send_replace` so a consumer
                // that missed three samples reads the newest one instead of a
                // backlog, and a consumer that has gone away does not stop the
                // feed.
                self.latency_tx.send_replace(Some(neutral_latency(&sample)));
                EventFlow::Handled
            }
            Mt5Event::SequenceAnomaly {
                anomaly,
                from_ms,
                to_ms,
            } => {
                let event = crate::continuity::from_mt5(anomaly, from_ms, to_ms);
                self.live_event(FeedEvent::Continuity(event)).await
            }
            // Ahead of the prints it stamps, in the same channel, so the
            // consumer holds the reading before the print.
            Mt5Event::DealCounter(sample) => self.live_event(FeedEvent::DealCounter(sample)).await,
            Mt5Event::Settlement(reading) => self.on_settlement(reading).await,
            Mt5Event::Live(trade) => self.live_event(FeedEvent::Live(trade)).await,
        }
    }

    /// One event of the live tape: held behind a running refill, else sent.
    async fn live_event(&mut self, event: FeedEvent) -> EventFlow {
        let event = match self.hold_behind_refill(event).await {
            Ok(flow) => return flow,
            Err(event) => event,
        };
        match event {
            FeedEvent::Live(trade) => self.forward_live(trade).await,
            other => self.send(other).await,
        }
    }

    /// A new bridge session's price facts: the venue's decimals, and no
    /// settlement until this session reads one — the last one's may be for
    /// another day.
    async fn open_quote(&mut self, digits: u32) -> EventFlow {
        if let EventFlow::UiGone = self.on_settlement(None).await {
            return EventFlow::UiGone;
        }
        self.send(FeedEvent::PriceDecimals(digits)).await
    }

    /// A settlement reading as a day reference, windowed by the bridge
    /// session ([`quantick_feed_mt5::SettlementReadings`]); the tab holds it
    /// beside the ones it does not overlap, so a settlement published after
    /// the close leaves the close's own reference in place. A reading with
    /// no price withdraws them, and is not sent when none was.
    async fn on_settlement(&mut self, reading: Option<quantick_feed_mt5::Settlement>) -> EventFlow {
        let reference = reading.map(|settled| {
            use quantick_sources::day_reference::DayReference;
            DayReference::previous_settlement(settled.price, settled.from_ms, settled.until_ms)
        });
        if !std::mem::replace(&mut self.settled, reference.is_some()) && reference.is_none() {
            return EventFlow::Handled;
        }
        self.send(FeedEvent::DayReference(reference)).await
    }

    async fn on_status(&mut self, status: Mt5Status) -> EventFlow {
        // Any status proves the listener is up: a bind failure that later
        // repeats deserves a fresh report.
        self.listener.status_seen();
        // The connection's own story, told where the user is looking. A
        // connected bridge clears whatever the startup reported; a lost one
        // replaces it.
        let notice = match &status {
            Mt5Status::Connected {
                tape,
                book_levels,
                history_paging,
                deal_counter,
                digits,
                ..
            } => {
                self.bridge_connected.store(true, Ordering::Relaxed);
                // What this symbol really offers is known only now. Publishing
                // it withdraws the affordances it cannot back — before the
                // user clicks one.
                //
                // Candle history reports what is held rather than what the
                // hello promised: on a first connection nothing is, and on a
                // reconnect the previous session's block still is.
                let _ = self.caps_tx.send(session_capabilities(
                    *tape,
                    *book_levels,
                    self.candles.block().is_some(),
                    self.candles.generation(),
                    self.candles.daily_generation(),
                    *history_paging,
                    *deal_counter,
                ));
                if let EventFlow::UiGone = self.open_quote(*digits).await {
                    return EventFlow::UiGone;
                }
                FeedNotice::Connected
            }
            Mt5Status::Waiting { .. } => {
                FeedNotice::working("waiting for the MetaTrader bridge to connect")
            }
            // Losing the bridge clears the flag as well as reporting it. The
            // supervisor reads the flag as "is one feeding us *now*", so a
            // terminal that restarts mid-session gets picked back up — without
            // this, "reconnecting" is a promise nobody keeps.
            Mt5Status::Lost { .. } => {
                // A refill the session died in ends here, with the part it
                // did not reach marked, before the loss is recorded against
                // the tape it released.
                if let EventFlow::UiGone = self.abort_refill(BackfillStop::SessionLost).await {
                    return EventFlow::UiGone;
                }
                self.stray_refill_page = false;
                let page_owed = self.tape.session_lost();
                self.bridge_connected.store(false, Ordering::Relaxed);
                // A click can land in the gap between a session clearing its
                // pager and this status arriving: `bridge_connected` still
                // reads true, so the request is queued against a connection
                // that is already gone. Nothing downstream will ever answer it,
                // and the chart counts loads — so it is answered here.
                if page_owed {
                    warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "MT5_LOAD_OLDER_REFUSED",
                        symbol = %self.symbol,
                        reason = "session_lost",
                        action = "answer_empty",
                        "the bridge went away with a page request outstanding"
                    );
                    if self
                        .tx
                        .send(FeedEvent::HistoryPrepended(Vec::new()))
                        .await
                        .is_err()
                    {
                        return EventFlow::UiGone;
                    }
                }
                FeedNotice::reconnecting("the MetaTrader bridge disconnected — reconnecting")
            }
        };
        // A held notice stays until a session connects.
        for notice in self.latch.admit(notice) {
            let _ = self.notice_tx.send(notice).await;
        }
        // The port is open: a missing script goes last, over the line above
        // and over a bind failure that is now past.
        if let Mt5Status::Waiting { .. } = status
            && let Some(held) = self.latch.repeat_when_waiting()
        {
            let _ = self.notice_tx.send(held).await;
        }
        log_status(&self.symbol, &status);
        EventFlow::Handled
    }

    async fn on_history_block(&mut self, batch: Vec<quantick_engine::Trade>) -> EventFlow {
        match self.tape.history_block(batch) {
            HistoryBlock::Empty => EventFlow::Skipped,
            HistoryBlock::Opening(batch) => {
                info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_HISTORY_READY",
                    symbol = %self.symbol,
                    count = batch.len(),
                    "bridge history ready"
                );
                self.send(FeedEvent::HistoryPrepended(batch)).await
            }
            // Reconnect history: the hole between the chart and this block
            // is refilled before the live tape goes on (see `gap_fill.rs`).
            HistoryBlock::Resumed { block, seam } => self.on_resumed(block, seam).await,
        }
    }

    async fn on_opening_slice(
        &mut self,
        trades: Vec<quantick_engine::Trade>,
        remaining: Option<u64>,
    ) -> EventFlow {
        // The session a running refill reads: part of the hole, not a prepend.
        if let Some(fill) = self.refill.as_mut() {
            fill.opening(trades);
            return self.drive_refill().await;
        }
        match self.tape.opening_slice(trades) {
            // A reconnect re-runs the bridge's whole opening block, so these
            // slices cover a session the chart already holds. Every trade in
            // them would fail the older-than filter and be dropped one at a
            // time, thirty times, after being mapped -- so they are refused
            // here instead, once, out loud. The wire cost is the bridge's to
            // avoid and it cannot know where the chart reaches; that is
            // recorded as a deferral rather than hidden.
            OpeningSlice::AlreadyHeld { count } => {
                info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_OPENING_PAGE_AFTER_RESUME",
                    symbol = %self.symbol,
                    count,
                    remaining = ?remaining,
                    action = "drop",
                    "an opening slice arrived for a session the chart already holds"
                );
                EventFlow::Skipped
            }
            // The rest of the trading session, arriving behind the slice the
            // chart opened on.
            OpeningSlice::Prepend {
                older,
                overlap_dropped,
            } => {
                info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_OPENING_PAGE_READY",
                    symbol = %self.symbol,
                    count = older.len(),
                    overlap_dropped,
                    remaining = ?remaining,
                    "a slice of the opening session is ready to prepend"
                );
                // `OpeningPrepended`, never `HistoryPrepended`: the chart must
                // draw these and must not read them as the answer to a press.
                self.send(FeedEvent::OpeningPrepended {
                    trades: older,
                    remaining,
                })
                .await
            }
        }
    }

    async fn on_history_page(
        &mut self,
        trades: Vec<quantick_engine::Trade>,
        exhausted: bool,
        scanned_to_utc_ms: Option<i64>,
    ) -> EventFlow {
        if self.refill_wants_page() {
            return self
                .take_refill_page(trades, exhausted, scanned_to_utc_ms)
                .await;
        }
        // The answer to one click. Empty is a legitimate answer and still has
        // to be forwarded: `HistoryPrepended` is what stops the chart's loading
        // indicator, so an empty block swallowed here would be a spinner that
        // never stops.
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_HISTORY_PAGE_READY",
            symbol = %self.symbol,
            count = trades.len(),
            exhausted,
            scanned_to_utc_ms = ?scanned_to_utc_ms,
            "a page of older ticks is ready to prepend"
        );
        let Trimmed {
            older,
            overlap_dropped,
        } = self.tape.history_page(trades, scanned_to_utc_ms);
        if overlap_dropped != 0 {
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_HISTORY_PAGE_OVERLAP_DROPPED",
                symbol = %self.symbol,
                dropped = overlap_dropped,
                kept = older.len(),
                "the page overlapped what the chart already holds"
            );
        }
        if let EventFlow::UiGone = self.send(FeedEvent::HistoryPrepended(older)).await {
            return EventFlow::UiGone;
        }
        if exhausted {
            // The terminal reached its own oldest tick for this symbol, so the
            // button has nothing left to fetch. Withdrawing it is the same rule
            // every other affordance follows: never offer what nothing can
            // back. A reconnect re-publishes the capability from the fresh
            // hello, which is right — a terminal that downloaded more history
            // in the meantime has more to give.
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_HISTORY_EXHAUSTED",
                symbol = %self.symbol,
                action = "withdraw_paging",
                "the terminal has no ticks older than the chart now holds"
            );
            self.caps_tx.send_modify(|caps| caps.history_paging = false);
        }
        // A refill refused the pager while this page travelled asks now.
        self.drive_refill().await
    }

    fn on_session_busy(
        &self,
        peer: &str,
        peer_symbol: Option<&str>,
        diagnosis: &'static str,
        advice: &'static str,
    ) {
        let symbol = &self.symbol;
        // The refusal has always been logged; it has never been *seen*. Until
        // now the chart went on saying "waiting for the bridge" while the
        // answer sat in a file — and the person who needs it is the one who
        // just attached a second EA, looking at that window.
        warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_SESSION_BUSY",
            symbol = %symbol,
            peer = %peer,
            peer_symbol = %peer_symbol.unwrap_or("-"),
            diagnosis,
            action = "notify_user",
            "another bridge was refused on this port"
        );
        let headline = match peer_symbol {
            Some(other) => format!(
                "another MetaTrader bridge tried to use {symbol}'s port (it streams {other})"
            ),
            None => format!("another MetaTrader bridge tried to use {symbol}'s port"),
        };
        // try_send, not send: unlike a connection transition this repeats for
        // as long as the mistake lasts — an EA retrying on its own timer
        // produces one per attempt. Awaiting a full channel would stall the
        // feed itself, and losing a duplicate of a message already on screen
        // costs nothing.
        self.latch.raise(None, None);
        let _ = self
            .notice_tx
            .try_send(FeedNotice::attention(headline, advice));
    }

    fn on_rates(&mut self, interval_ms: i64, bars: Vec<quantick_engine::Bar>, partial: bool) {
        // Not forwarded on arrival: nobody may have asked yet, and an
        // unrequested reply would resolve a load the pane never started. Held
        // until it does ask.
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_RATES_READY",
            symbol = %self.symbol,
            interval_ms,
            bars = bars.len(),
            partial,
            "bridge pushed candle history; holding it for the next request"
        );
        // A D1 candle opens at the server's midnight, which is UTC midnight
        // only on a UTC server. Said once per block rather than silently
        // re-cut: the fold places each candle in the UTC day holding most of
        // it, exact for a session inside one UTC day and the nearest day
        // otherwise.
        if interval_ms == quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS
            && let Some(first) = bars.first()
            && first.open_time.rem_euclid(interval_ms) != 0
        {
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_RATES_SERVER_DAY",
                symbol = %self.symbol,
                day_opens_at_utc_ms = first.open_time.rem_euclid(interval_ms),
                action = "place_by_midpoint",
                "daily candles are cut at the server's midnight, not UTC's; each \
                 is placed in the UTC day holding most of it"
            );
        }
        self.candles.store(OhlcvBlock {
            interval_ms,
            bars,
            complete: !partial,
        });
        let (generation, daily_generation) =
            (self.candles.generation(), self.candles.daily_generation());
        // A block is in hand, and — the part the boolean cannot say — the
        // answer just changed. A replacement block on a reconnect moves the
        // counter even though the flag was already true, which is the only way
        // a consumer holding an empty first block ever learns to ask again.
        self.caps_tx.send_modify(|caps| {
            caps.ohlcv_history = true;
            caps.ohlcv_generation = generation;
            caps.ohlcv_daily_generation = daily_generation;
        });
    }

    async fn on_command(&mut self, cmd: Option<FeedCommand>) -> ControlFlow<()> {
        match cmd {
            // The one command a live session answers differently from a dead
            // one. Everything else is stateless enough for `answer_command` to
            // serve from anywhere, which is why the bind-retry and
            // dead-listener paths can share it.
            Some(FeedCommand::LoadOlder { count }) => {
                match request_older_history(
                    &self.symbol,
                    count,
                    self.tape.paging_floor_ms(),
                    self.refill_owns_pager(),
                    &self.history_pager,
                    self.bridge_connected.load(Ordering::Relaxed),
                    &self.tx,
                )
                .await
                {
                    RequestOutcome::Asked => self.tape.page_asked(),
                    RequestOutcome::AnsweredHere => {}
                    RequestOutcome::UiGone => return ControlFlow::Break(()),
                }
            }
            Some(cmd) => {
                let held = Held {
                    book_capture: &self.book_capture,
                    candles: &self.candles,
                    tape: &mut self.tape,
                };
                if !answer_command(&self.symbol, cmd, &self.tx, held).await {
                    return ControlFlow::Break(()); // UI gone
                }
            }
            None => return ControlFlow::Break(()), // UI dropped the command sender
        }
        ControlFlow::Continue(())
    }

    /// The listener task ended: answer what it left owed, then step the
    /// listener's lifecycle and carry out the step.
    async fn on_listener_ended(
        &mut self,
        server: &mut JoinHandle<Result<(), Mt5Error>>,
        cmd_rx: &mut mpsc::Receiver<FeedCommand>,
    ) -> Relisten {
        // Including the request already in the pager. A session that ends
        // cleanly answers its own outstanding request; a task that *panicked*
        // never reached that code, and the pager it left behind is gone with
        // it. Either way the chart is still counting a load nobody will end.
        if self.tape.listener_ended() {
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_LOAD_OLDER_REFUSED",
                symbol = %self.symbol,
                reason = "listener_ended",
                action = "answer_empty",
                "the bridge listener ended with a page request outstanding"
            );
            if self
                .tx
                .send(FeedEvent::HistoryPrepended(Vec::new()))
                .await
                .is_err()
            {
                return Relisten::UiGone;
            }
        }
        let (exit, bind_error) = match server.await {
            Ok(Err(e @ Mt5Error::NotThisMachine { .. })) => {
                error!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_LISTEN_REFUSED",
                    symbol = %self.symbol,
                    listen_addr = %self.endpoint.listen_addr,
                    %e,
                    action = "feed_stays_closed",
                    "change only the host of [metatrader] listen_addr to 127.0.0.1"
                );
                let notice = not_local_notice(&self.symbol, &self.listen_setting);
                let _ = self.notice_tx.send(notice).await;
                (ListenerExit::Refused, None)
            }
            Ok(Err(e)) => {
                error!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_BIND_FAILED",
                    symbol = %self.symbol,
                    listen_addr = %self.endpoint.listen_addr,
                    from_ports_map = self.endpoint.from_ports_map,
                    %e,
                    retry_in_s = BIND_RETRY.as_secs(),
                    "MT5 bridge listener could not bind (another quantick, or \
                     another symbol on this port?); retrying until it frees"
                );
                let message = e.to_string();
                (ListenerExit::BindFailed { message }, Some(e))
            }
            Ok(Ok(())) => (ListenerExit::Finished, None),
            Err(e) => {
                error!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_SERVER_PANIC",
                    symbol = %self.symbol,
                    %e,
                    "MT5 bridge listener crashed"
                );
                (ListenerExit::Panicked, None)
            }
        };
        let held = Held {
            book_capture: &self.book_capture,
            candles: &self.candles,
            tape: &mut self.tape,
        };
        match self.listener.exited(exit) {
            AfterExit::RetryBind { report } => {
                // A port already taken is the ordinary failure once several
                // symbols stream at once, and a log line is not where the user
                // is looking. Reported once per distinct error, not once per
                // retry: the card would otherwise repaint every few seconds
                // while the holder lives.
                if let Some(e) = bind_error.filter(|_| report) {
                    let _ = self
                        .notice_tx
                        .send(bind_failure_notice(&self.symbol, &e))
                        .await;
                }
                let served =
                    serve_commands_for(BIND_RETRY, &self.symbol, &self.tx, cmd_rx, held).await;
                if served {
                    Relisten::Rebind
                } else {
                    Relisten::UiGone
                }
            }
            AfterExit::ServeUntilGone => {
                idle_serve_commands(&self.symbol, &self.tx, cmd_rx, held).await;
                Relisten::Dead
            }
        }
    }
}
