//! Multiplexed provider plugin session hub.
//!
//! **Owner & contract:** [`PluginSessionHub`] owns one authenticated
//! [`SessionTransport`] (and optional [`SupervisedProcess`]) and multiplexes
//! any number of chart-tab subscribers over it:
//! - Per-symbol reference counting for `subscribe_tape` / `unsubscribe_tape`
//!   and `subscribe_book` / `unsubscribe_book`.
//! - Unique monotonic `request_id` allocation and response routing for
//!   `fetch_ohlcv` and `load_older`.
//! - Wire-to-domain conversion into `quantick_engine::Trade`,
//!   `quantick_engine::Bar`, `quantick_orderbook::DepthEvent`, and
//!   `quantick_sources::feed_event::FeedEvent`, with deal counter readings
//!   derived from the prints' `deal_count` ([`crate::deal_tally`]).
//! - A symbol subscribed again hears nothing the plugin sent for the earlier
//!   subscription: a `ping` goes out ahead of the new `subscribe_tape`, and the
//!   symbol's tape is dropped until its `pong`.
//! - A late subscriber to a symbol already streaming hears the tape delivered so far
//!   ([`crate::tape_cache`]).
//! - A subscriber too slow for its prints is told the gap ([`crate::tape_out`]).
//! - A line it cannot read is dropped, not the session: what it may have cost
//!   is marked ([`crate::unread`], `lost`).
//! - A plugin pinged and not heard for three times [`crate::SILENCE_LIMIT_MS`]
//!   is ended.
//! - Clean plugin shutdown when the last active subscriber drops.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use quantick_engine::{Bar, DealSample, Side, Trade};
use quantick_orderbook::{
    BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent, DepthResyncReason, DepthStatus,
};
use quantick_sources::config::FeedCapabilities;
use quantick_sources::day_reference::{DayReference, UTC_DAY_MS};
use quantick_sources::feed_event::{FeedContinuity, FeedEvent, FeedGap};
use quantick_sources::ohlcv::OhlcvSlice;
use quantick_sources::plugin::{
    HostToPluginMsg, PluginBookCoverage, PluginBookLevelWire, PluginCandleWire, PluginManifest,
    PluginNoticeLevel, PluginToHostMsg, PluginTradeSide, PluginTradeWire,
};
use rust_decimal::Decimal;
use tokio::sync::{mpsc, watch};
use tracing::{debug, warn};

use crate::PluginError;
use crate::deal_tally::DealTally;
use crate::exec_session::PING_INTERVAL;
use crate::supervisor::{
    PluginHello, SessionReader, SessionTransport, SessionWriter, SupervisedProcess,
};
use crate::tape_cache::TapeCache;
use crate::tape_out::TapeOut;
use crate::unread::{Health, Unread};
use crate::{MAX_LINE_BYTES, parse_plugin_line};

mod lost;
mod subscribe;
mod symbols;
pub use symbols::{SymbolsAnswer, SymbolsRefused};

/// Transport or operator notice emitted by a plugin session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginNotice {
    Connected,
    Reconnecting {
        headline: String,
    },
    Clear,
    Working {
        headline: String,
    },
    Attention {
        headline: String,
        next_step: String,
        unlisted: Option<String>,
    },
}

/// Commands a single subscriber (chart tab) can send to its [`PluginSessionHub`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubscriberCommand {
    SetBookCapture {
        enabled: bool,
        initial_generation: u64,
    },
    RestartBookCapture {
        initial_generation: u64,
    },
    FetchOhlcv {
        interval_ms: i64,
        span_ms: i64,
        before_ms: Option<i64>,
    },
    LoadOlder {
        before_ms: i64,
        count: usize,
    },
}

/// Per-tab subscription channels returned by [`PluginSessionHub::subscribe`].
///
/// Dropping `commands` (or the whole struct) unsubscribes the tab from the hub,
/// decrementing tape/book refcounts and shutting down the plugin once the last
/// subscriber leaves.
pub struct PluginSubscription {
    pub events: mpsc::Receiver<FeedEvent>,
    pub book_events: mpsc::Receiver<DepthEvent>,
    pub notices: mpsc::Receiver<PluginNotice>,
    pub capabilities: watch::Receiver<FeedCapabilities>,
    pub commands: mpsc::Sender<SubscriberCommand>,
}

/// Bounded capacity of the hub's internal control channel.
pub const CONTROL_CHANNEL_CAPACITY: usize = 256;

/// Cloneable handle to one running multiplexed plugin session.
#[derive(Clone, Debug)]
pub struct PluginSessionHub {
    plugin_id: String,
    initial_caps: FeedCapabilities,
    control_tx: mpsc::Sender<HubControl>,
}

static NEXT_SUBSCRIBER_ID: AtomicU64 = AtomicU64::new(1);

enum HubControl {
    /// End the session if nothing ever subscribed; answers whether it did.
    EndUnlessSubscribed {
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    ListSymbols {
        query: String,
        reply: tokio::sync::oneshot::Sender<SymbolsAnswer>,
    },
    Subscribe {
        sub_id: u64,
        symbol: String,
        backfill_count: Option<usize>,
        candles_only: bool,
        events_tx: mpsc::Sender<FeedEvent>,
        book_tx: mpsc::Sender<DepthEvent>,
        notices_tx: mpsc::Sender<PluginNotice>,
        caps_tx: watch::Sender<FeedCapabilities>,
    },
    Command {
        sub_id: u64,
        command: SubscriberCommand,
    },
    Unsubscribe {
        sub_id: u64,
    },
    Stop,
}

/// Book events a subscriber may queue before the hub falls back to re-sending
/// a whole image: the feed host's depth channel and the UI's
/// per-frame drain are sized for this, so a frame stall at a full-book venue's
/// few thousand updates a second does not cut a gap.
pub const BOOK_EVENT_CHANNEL_CAPACITY: usize = 8_192;

struct SubscriberState {
    symbol: String,
    /// The way into the tab's events, which marks prints that did not fit.
    tape: TapeOut,
    book_tx: mpsc::Sender<DepthEvent>,
    notices_tx: mpsc::Sender<PluginNotice>,
    caps_tx: watch::Sender<FeedCapabilities>,
    /// It asked for no tape, so it holds none of the symbol's.
    candles_only: bool,
    book_enabled: bool,
    book_generation: u64,
    book_synchronized: bool,
    book_last_update_id: u64,
    book_needs_resync: bool,
    /// A snapshot already went out at `book_generation`: the next one must
    /// advance it, because the order-flow history accepts one snapshot per
    /// generation and drops every delta after a repeated one.
    book_image_sent: bool,
}

struct CachedBook {
    last_update_id: u64,
    last_timestamp_ms: i64,
    bids: BTreeMap<Decimal, Decimal>,
    asks: BTreeMap<Decimal, Decimal>,
    coverage: BookCoverage,
}

impl CachedBook {
    fn from_snapshot(
        update_id: u64,
        timestamp_ms: i64,
        bids: &[BookLevel],
        asks: &[BookLevel],
        coverage: Option<PluginBookCoverage>,
    ) -> Self {
        let mut bid_map = BTreeMap::new();
        for lvl in bids {
            if lvl.quantity() > Decimal::ZERO {
                bid_map.insert(lvl.price(), lvl.quantity());
            }
        }
        let mut ask_map = BTreeMap::new();
        for lvl in asks {
            if lvl.quantity() > Decimal::ZERO {
                ask_map.insert(lvl.price(), lvl.quantity());
            }
        }
        Self {
            last_update_id: update_id,
            last_timestamp_ms: timestamp_ms,
            bids: bid_map,
            asks: ask_map,
            coverage: match coverage {
                None => BookCoverage::Full,
                Some(PluginBookCoverage::Limited(levels)) => BookCoverage::Limited {
                    levels_per_side: levels as usize,
                },
                Some(PluginBookCoverage::Window(levels)) => BookCoverage::Window {
                    levels_per_side: levels as usize,
                },
            },
        }
    }

    fn apply_delta(
        &mut self,
        update_id: u64,
        timestamp_ms: i64,
        bids: &[BookLevel],
        asks: &[BookLevel],
    ) {
        for lvl in bids {
            if lvl.quantity().is_zero() {
                self.bids.remove(&lvl.price());
            } else {
                self.bids.insert(lvl.price(), lvl.quantity());
            }
        }
        for lvl in asks {
            if lvl.quantity().is_zero() {
                self.asks.remove(&lvl.price());
            } else {
                self.asks.insert(lvl.price(), lvl.quantity());
            }
        }
        self.last_update_id = update_id;
        self.last_timestamp_ms = timestamp_ms;
    }

    fn to_snapshot(&self) -> (BookSnapshot, usize, usize) {
        let bids: Vec<BookLevel> = self
            .bids
            .iter()
            .rev()
            .filter_map(|(&price, &qty)| BookLevel::new(price, qty).ok())
            .collect();
        let asks: Vec<BookLevel> = self
            .asks
            .iter()
            .filter_map(|(&price, &qty)| BookLevel::new(price, qty).ok())
            .collect();
        let bid_count = bids.len();
        let ask_count = asks.len();
        (
            BookSnapshot::new(self.last_update_id, bids, asks, self.coverage),
            bid_count,
            ask_count,
        )
    }
}

impl SubscriberState {
    fn try_publish_book_image(&mut self, cached: &CachedBook, price_step: Option<Decimal>) -> bool {
        if self.book_tx.capacity() < 2 {
            self.book_needs_resync = true;
            return false;
        }
        let (snapshot, bid_levels, ask_levels) = cached.to_snapshot();
        let symbol = self.symbol.clone();
        let sequence = cached.last_update_id;
        // Each UI capture epoch reserves `BOOK_GENERATION_STRIDE` generations
        // for exactly this: a re-sent image is a reconnect generation.
        if self.book_image_sent {
            self.book_generation = self.book_generation.saturating_add(1);
        }
        self.book_image_sent = true;
        let snapshot_sent = self.book_tx.try_send(DepthEvent::Snapshot {
            symbol: symbol.clone(),
            generation: self.book_generation,
            observed_at_ms: cached.last_timestamp_ms,
            effective_at_ms: cached.last_timestamp_ms,
            price_step,
            snapshot,
        });
        let status_sent = snapshot_sent.is_ok()
            && self
                .book_tx
                .try_send(DepthEvent::Status {
                    symbol,
                    generation: self.book_generation,
                    status: DepthStatus::Synchronized {
                        last_update_id: sequence,
                        bid_levels,
                        ask_levels,
                    },
                })
                .is_ok();
        self.book_needs_resync = !status_sent;
        if status_sent {
            self.book_synchronized = true;
            self.book_last_update_id = sequence;
        }
        status_sent
    }
}

struct HubActor {
    plugin_id: String,
    reader: SessionReader,
    writer: SessionWriter,
    process: Option<SupervisedProcess>,
    session_caps: FeedCapabilities,
    symbol_caps: BTreeMap<String, FeedCapabilities>,
    subscribers: BTreeMap<u64, SubscriberState>,
    tape_refcounts: BTreeMap<String, usize>,
    /// Every symbol whose tape was unsubscribed once; while it is subscribed
    /// again, the `ping` whose `pong` ends what the plugin sent before.
    ended_tapes: BTreeMap<String, Option<u64>>,
    book_refcounts: BTreeMap<String, usize>,
    cached_books: BTreeMap<String, CachedBook>,
    trade_agg_ids: BTreeMap<String, u64>,
    deal_tally: DealTally,
    tape_cache: TapeCache,
    last_trade_price: BTreeMap<String, Decimal>,
    last_trade_side: BTreeMap<String, Side>,
    book_sequences: BTreeMap<String, u64>,
    symbol_tick_sizes: BTreeMap<String, Decimal>,
    /// The last price each symbol's quote states, for tabs that join too;
    /// `None` once a live print answered it.
    venue_last: BTreeMap<String, Option<(Decimal, i64)>>,
    /// The last day reference each symbol's quote gave.
    day_references: BTreeMap<String, DayReference>,
    pending_ohlcv: BTreeMap<u64, (u64, i64)>,
    /// The subscriber each request is for, the market time its page must be
    /// older than, and whether another page moved that time since.
    pending_load_older: BTreeMap<u64, (u64, i64, bool)>,
    /// The `list_symbols` requests not yet answered.
    pending_symbols: BTreeMap<u64, tokio::sync::oneshot::Sender<SymbolsAnswer>>,
    next_request_id: u64,
    ever_had_subscriber: bool,
    health: Health,
    /// The newest print of each symbol handed to its tabs.
    newest_print_ms: BTreeMap<String, i64>,
    /// Symbols that lost a line, and the last print before it.
    owed_gaps: BTreeMap<String, i64>,
    /// How often each symbol's book was asked for again, until a whole one.
    book_asks: BTreeMap<String, u8>,
    /// The causes of dropped lines already told, by kind.
    causes_told: BTreeSet<(bool, String)>,
}

impl PluginSessionHub {
    /// Launch a supervised plugin process and start a multiplexed hub over its
    /// authenticated loopback transport.
    ///
    /// # Errors
    ///
    /// Propagates [`SupervisedProcess::spawn_and_connect`] errors.
    pub async fn spawn_process(
        manifest: &PluginManifest,
        install_dir: &Path,
    ) -> Result<Self, PluginError> {
        let (hello, transport, process) =
            SupervisedProcess::spawn_and_connect(manifest, install_dir).await?;
        Ok(Self::from_transport(hello, transport, Some(process)))
    }

    /// Start a multiplexed hub over an already-authenticated
    /// [`SessionTransport`]. Pass `process = None` in tests using an in-process
    /// loopback fake plugin.
    #[must_use]
    pub fn from_transport(
        hello: PluginHello,
        transport: SessionTransport,
        process: Option<SupervisedProcess>,
    ) -> Self {
        let initial_caps = FeedCapabilities::from(hello.capabilities);
        let plugin_id = hello.plugin_id.clone();
        let (control_tx, control_rx) = mpsc::channel(CONTROL_CHANNEL_CAPACITY);
        let (reader, writer) = transport.into_split();

        let actor = HubActor {
            plugin_id: plugin_id.clone(),
            reader,
            writer,
            process,
            session_caps: initial_caps,
            symbol_caps: BTreeMap::new(),
            subscribers: BTreeMap::new(),
            tape_refcounts: BTreeMap::new(),
            ended_tapes: BTreeMap::new(),
            book_refcounts: BTreeMap::new(),
            cached_books: BTreeMap::new(),
            trade_agg_ids: BTreeMap::new(),
            deal_tally: DealTally::default(),
            tape_cache: TapeCache::default(),
            last_trade_price: BTreeMap::new(),
            last_trade_side: BTreeMap::new(),
            book_sequences: BTreeMap::new(),
            symbol_tick_sizes: BTreeMap::new(),
            venue_last: BTreeMap::new(),
            day_references: BTreeMap::new(),
            pending_ohlcv: BTreeMap::new(),
            pending_load_older: BTreeMap::new(),
            pending_symbols: BTreeMap::new(),
            next_request_id: 1,
            ever_had_subscriber: false,
            health: Health::default(),
            newest_print_ms: BTreeMap::new(),
            owed_gaps: BTreeMap::new(),
            book_asks: BTreeMap::new(),
            causes_told: BTreeSet::new(),
        };

        tokio::spawn(actor.run(control_rx));

        Self {
            plugin_id,
            initial_caps,
            control_tx,
        }
    }

    /// The plugin identifier served by this hub.
    #[must_use]
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// End the session, subscribers and all; returns once the process has
    /// exited, or was killed and waited for as long as a kill is.
    pub async fn stop(&self) {
        let _ = self.control_tx.send(HubControl::Stop).await;
        self.control_tx.closed().await;
    }

    /// Whether the underlying hub task has exited.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.control_tx.is_closed()
    }
}

impl HubActor {
    async fn run(mut self, mut control_rx: mpsc::Receiver<HubControl>) {
        let mut catch_up = tokio::time::interval(Duration::from_millis(100));
        catch_up.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // The first one an interval from now: a session just opened is not asked.
        let first = tokio::time::Instant::now() + PING_INTERVAL;
        let mut pings = tokio::time::interval_at(first, PING_INTERVAL);
        pings.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let ends = tokio::select! {
                _ = catch_up.tick() => {
                    self.retry_book_images();
                    for sub in self.subscribers.values_mut() {
                        sub.tape.mark_gap();
                    }
                    None
                }
                _ = pings.tick() => self.ping().await,
                control = control_rx.recv() => {
                    match control {
                        Some(msg) => {
                            if !self.handle_control(msg).await {
                                break;
                            }
                        }
                        None => {
                            self.shutdown_session().await;
                            break;
                        }
                    }
                    None
                }
                incoming = self.reader.recv_line() => {
                    match incoming {
                        Ok(Some(line)) => self.handle_line(&line).await,
                        Ok(None) => {
                            debug!(plugin_id = %self.plugin_id, "plugin transport reached EOF");
                            Some("plugin connection closed".to_owned())
                        }
                        // The reader skips the rest of it, so the session goes on.
                        Err(PluginError::FrameTooLarge { .. }) => {
                            let bytes = format!("over {MAX_LINE_BYTES}");
                            self.drop_line(Unread::ANY, bytes).await
                        }
                        Err(err) => {
                            warn!(plugin_id = %self.plugin_id, error = %err, "plugin transport error");
                            Some(err.to_string())
                        }
                    }
                }
            };
            if let Some(reason) = ends {
                let dropped = self.health.dropped;
                warn!(plugin_id = %self.plugin_id, reason, dropped, "plugin session ended");
                self.handle_disconnect(&reason);
                break;
            }
        }
    }

    /// Ask the plugin for a `pong`, unless it has been quiet too long or has
    /// stopped reading.
    async fn ping(&mut self) -> Option<String> {
        if let Some(reason) = self.health.pinged() {
            return Some(reason);
        }
        let seq = self.allocate_request_id();
        let msg = HostToPluginMsg::Ping { seq };
        // A failed write is left to the reader, which sees the connection end.
        match tokio::time::timeout(PING_INTERVAL, self.writer.send(&msg)).await {
            Ok(_) => None,
            Err(_) => Some("it stopped reading what quantick sends".to_owned()),
        }
    }

    async fn handle_line(&mut self, line: &[u8]) -> Option<String> {
        if line.trim_ascii().is_empty() {
            return None;
        }
        let parsed = std::str::from_utf8(line)
            .ok()
            .and_then(|text| parse_plugin_line(text).ok());
        match parsed {
            Some(msg) => {
                self.health.read();
                self.handle_plugin_msg(msg);
                None
            }
            None => {
                let bytes = line.trim_ascii_end().len().to_string();
                self.drop_line(Unread::of(line), bytes).await
            }
        }
    }

    async fn handle_control(&mut self, msg: HubControl) -> bool {
        match msg {
            HubControl::EndUnlessSubscribed { reply } => {
                let ends = !self.ever_had_subscriber;
                if ends {
                    self.shutdown_session().await;
                }
                let _ = reply.send(ends);
                !ends
            }
            HubControl::ListSymbols { query, reply } => {
                self.ask_symbols(query, reply).await;
                true
            }
            HubControl::Subscribe {
                sub_id,
                symbol,
                backfill_count,
                candles_only,
                events_tx,
                book_tx,
                notices_tx,
                caps_tx,
            } => {
                self.ever_had_subscriber = true;
                let caps = self
                    .symbol_caps
                    .get(&symbol)
                    .copied()
                    .unwrap_or(self.session_caps);
                caps_tx.send_replace(caps);

                self.subscribers.insert(
                    sub_id,
                    SubscriberState {
                        symbol: symbol.clone(),
                        tape: TapeOut::new(events_tx),
                        book_tx,
                        notices_tx,
                        caps_tx,
                        candles_only,
                        book_enabled: false,
                        book_generation: 0,
                        book_synchronized: false,
                        book_last_update_id: 0,
                        book_needs_resync: false,
                        book_image_sent: false,
                    },
                );

                if candles_only {
                    return true;
                }
                self.hand_references(sub_id, &symbol);

                let count = self.tape_refcounts.entry(symbol.clone()).or_insert(0);
                *count += 1;
                if *count == 1 {
                    self.venue_last.remove(&symbol);
                    if self.ended_tapes.contains_key(&symbol) {
                        let seq = self.allocate_request_id();
                        self.ended_tapes.insert(symbol.clone(), Some(seq));
                        let _ = self.writer.send(&HostToPluginMsg::Ping { seq }).await;
                    }
                    let _ = self
                        .writer
                        .send(&HostToPluginMsg::SubscribeTape {
                            symbol,
                            backfill_count,
                        })
                        .await;
                } else if let (Some(replay), Some(sub)) = (
                    self.tape_cache.replay(&symbol),
                    self.subscribers.get_mut(&sub_id),
                ) {
                    for event in replay.events {
                        sub.tape.send(&symbol, event);
                    }
                    if let Some(&Some((price, at_ms))) = self.venue_last.get(&symbol) {
                        sub.tape.pass(FeedEvent::VenueLast { price, at_ms });
                    }
                    if replay.connected {
                        let _ = sub.notices_tx.try_send(PluginNotice::Connected);
                    }
                }
                true
            }
            HubControl::Command { sub_id, command } => {
                self.handle_subscriber_command(sub_id, command).await;
                true
            }
            HubControl::Stop => {
                self.shutdown_session().await;
                false
            }
            HubControl::Unsubscribe { sub_id } => {
                let Some(sub) = self.subscribers.remove(&sub_id) else {
                    return true;
                };
                self.pending_ohlcv.retain(|_, (owner, _)| *owner != sub_id);
                self.pending_load_older
                    .retain(|_, (owner, ..)| *owner != sub_id);

                if sub.book_enabled {
                    self.decrement_book_refcount(&sub.symbol).await;
                }
                if !sub.candles_only {
                    self.decrement_tape_refcount(&sub.symbol).await;
                }

                if self.subscribers.is_empty() && self.ever_had_subscriber {
                    self.shutdown_session().await;
                    return false;
                }
                true
            }
        }
    }

    async fn handle_subscriber_command(&mut self, sub_id: u64, command: SubscriberCommand) {
        match command {
            SubscriberCommand::SetBookCapture {
                enabled,
                initial_generation,
            } => {
                let Some(sub) = self.subscribers.get_mut(&sub_id) else {
                    return;
                };
                let symbol = sub.symbol.clone();
                sub.book_generation = initial_generation;
                sub.book_image_sent = false;

                if enabled && !sub.book_enabled {
                    sub.book_enabled = true;
                    sub.book_synchronized = false;
                    sub.book_needs_resync = false;
                    let _ = sub.book_tx.try_send(DepthEvent::Status {
                        symbol: symbol.clone(),
                        generation: initial_generation,
                        status: DepthStatus::Connecting,
                    });
                    let count = self.book_refcounts.entry(symbol.clone()).or_insert(0);
                    *count += 1;
                    if *count == 1 {
                        let _ = self
                            .writer
                            .send(&HostToPluginMsg::SubscribeBook {
                                symbol,
                                depth: None,
                            })
                            .await;
                    } else if let Some(cached) = self.cached_books.get(&symbol) {
                        // Replay the maintained book image so late subscribers
                        // initialize their local OrderBook before any deltas.
                        let price_step = self.symbol_tick_sizes.get(&symbol).copied();
                        if let Some(sub) = self.subscribers.get_mut(&sub_id) {
                            sub.try_publish_book_image(cached, price_step);
                        }
                    }
                } else if !enabled && sub.book_enabled {
                    sub.book_enabled = false;
                    sub.book_synchronized = false;
                    sub.book_needs_resync = false;
                    let _ = sub.book_tx.try_send(DepthEvent::Status {
                        symbol: symbol.clone(),
                        generation: sub.book_generation,
                        status: DepthStatus::Stopped,
                    });
                    self.decrement_book_refcount(&symbol).await;
                }
            }
            SubscriberCommand::RestartBookCapture { initial_generation } => {
                let Some(sub) = self.subscribers.get_mut(&sub_id) else {
                    return;
                };
                let symbol = sub.symbol.clone();
                sub.book_generation = initial_generation;
                sub.book_image_sent = false;
                sub.book_synchronized = false;
                sub.book_needs_resync = false;
                if sub.book_enabled {
                    let _ = sub.book_tx.try_send(DepthEvent::Status {
                        symbol: symbol.clone(),
                        generation: initial_generation,
                        status: DepthStatus::Connecting,
                    });
                    // The kept book is the snapshot this tab needs. The plugin
                    // is asked only without one: a second subscribe would
                    // reach every tab on the symbol.
                    if let Some(cached) = self.cached_books.get(&symbol) {
                        let price_step = self.symbol_tick_sizes.get(&symbol).copied();
                        sub.try_publish_book_image(cached, price_step);
                    } else {
                        let _ = self
                            .writer
                            .send(&HostToPluginMsg::SubscribeBook {
                                symbol,
                                depth: None,
                            })
                            .await;
                    }
                }
            }
            SubscriberCommand::FetchOhlcv {
                interval_ms,
                span_ms,
                before_ms,
            } => {
                let Some(symbol) = self.subscribers.get(&sub_id).map(|s| s.symbol.clone()) else {
                    return;
                };
                let request_id = self.allocate_request_id();
                self.pending_ohlcv.insert(request_id, (sub_id, interval_ms));
                if self
                    .writer
                    .send(&HostToPluginMsg::FetchOhlcv {
                        request_id,
                        symbol,
                        interval_ms,
                        span_ms,
                        before_ms,
                    })
                    .await
                    .is_err()
                {
                    self.pending_ohlcv.remove(&request_id);
                    if let Some(sub) = self.subscribers.get(&sub_id) {
                        sub.tape.pass(FeedEvent::OhlcvHistory {
                            interval_ms,
                            bars: Vec::new(),
                            slice: OhlcvSlice::Last { complete: false },
                        });
                    }
                }
            }
            SubscriberCommand::LoadOlder { before_ms, count } => {
                let Some(symbol) = self.subscribers.get(&sub_id).map(|s| s.symbol.clone()) else {
                    return;
                };
                let request_id = self.allocate_request_id();
                self.pending_load_older
                    .insert(request_id, (sub_id, before_ms, false));
                if self
                    .writer
                    .send(&HostToPluginMsg::LoadOlder {
                        request_id,
                        symbol,
                        before_ms,
                        count,
                    })
                    .await
                    .is_err()
                {
                    self.pending_load_older.remove(&request_id);
                    if let Some(sub) = self.subscribers.get(&sub_id) {
                        sub.tape.pass(FeedEvent::HistoryPrepended(Vec::new()));
                    }
                }
            }
        }
    }

    fn retry_book_images(&mut self) {
        for sub in self.subscribers.values_mut() {
            if sub.book_enabled
                && sub.book_needs_resync
                && let Some(cached) = self.cached_books.get(&sub.symbol)
            {
                let price_step = self.symbol_tick_sizes.get(&sub.symbol).copied();
                sub.try_publish_book_image(cached, price_step);
            }
        }
    }

    fn handle_plugin_msg(&mut self, msg: PluginToHostMsg) {
        if tape_symbol(&msg)
            .is_some_and(|symbol| matches!(self.ended_tapes.get(symbol), Some(Some(_))))
        {
            return;
        }
        match msg {
            PluginToHostMsg::Trade { symbol, trade } => {
                let (reading, mut converted) = self.convert_prints(&symbol, &[trade]);
                self.tell_owed_gap(&symbol, &converted);
                self.tape_cache.live(&symbol, &converted);
                if let Some(trade) = converted.pop() {
                    self.answer_venue_last(&symbol);
                    self.deliver_prints(&symbol, reading, || FeedEvent::Live(trade.clone()));
                }
            }
            PluginToHostMsg::TradesBatch { symbol, trades } => {
                if trades.is_empty() {
                    return;
                }
                let (reading, converted) = self.convert_prints(&symbol, &trades);
                self.tell_owed_gap(&symbol, &converted);
                self.tape_cache.live(&symbol, &converted);
                self.answer_venue_last(&symbol);
                self.deliver_prints(&symbol, reading, || FeedEvent::LiveBatch(converted.clone()));
            }
            PluginToHostMsg::RecoveredTrades { symbol, trades } => {
                if trades.is_empty() {
                    return;
                }
                // Before the symbol's first print they are its opening, which a chart
                // kept across a reconnect screens for what it holds; a refill is not.
                let opening = !self.newest_print_ms.contains_key(&symbol);
                let (reading, converted) = self.convert_prints(&symbol, &trades);
                self.tell_owed_gap(&symbol, &converted);
                self.tape_cache.live(&symbol, &converted);
                let event = if opening {
                    FeedEvent::Backfilled
                } else {
                    FeedEvent::Refilled
                };
                self.deliver_prints(&symbol, reading, || event(converted.clone()));
            }
            PluginToHostMsg::TapeBackfill { symbol, trades, .. } => {
                // A frame still in flight when the last tab closed would open a tape holding only
                // the day's tail, and the resubscribe's full day joins it after that tail.
                if !self.tape_refcounts.contains_key(&symbol) {
                    return;
                }
                let (reading, converted) = self.convert_prints(&symbol, &trades);
                self.tell_owed_gap(&symbol, &converted);
                self.tape_cache.backfilled(&symbol, &converted);
                self.deliver_prints(&symbol, reading, || {
                    FeedEvent::Backfilled(converted.clone())
                });
            }
            PluginToHostMsg::TapeGap {
                symbol,
                from_ms,
                to_ms,
                missing_messages,
                non_monotonic,
            } => {
                let gap = (!non_monotonic).then_some(FeedGap { from_ms, to_ms });
                // A repeated id skipped none.
                let missing_messages = missing_messages.or(non_monotonic.then_some(0));
                let continuity = FeedContinuity {
                    gap,
                    missing_messages,
                    non_monotonic,
                };
                self.tell_gap(&symbol, continuity);
            }
            PluginToHostMsg::BookSnapshot {
                symbol,
                timestamp_ms,
                sequence,
                bids,
                asks,
                coverage,
            } => {
                self.book_asks.remove(&symbol);
                let update_id = self.next_book_sequence(&symbol, sequence);
                let bid_levels = convert_book_levels(&bids);
                let ask_levels = convert_book_levels(&asks);
                let book = CachedBook::from_snapshot(
                    update_id,
                    timestamp_ms,
                    &bid_levels,
                    &ask_levels,
                    coverage,
                );
                let price_step = self.symbol_tick_sizes.get(&symbol).copied();
                let cached: &CachedBook = match self.cached_books.entry(symbol.clone()) {
                    Entry::Occupied(mut slot) => {
                        slot.insert(book);
                        slot.into_mut()
                    }
                    Entry::Vacant(slot) => slot.insert(book),
                };
                for sub in self.subscribers.values_mut() {
                    if sub.symbol == symbol && sub.book_enabled {
                        sub.try_publish_book_image(cached, price_step);
                    }
                }
            }
            PluginToHostMsg::BookDelta {
                symbol,
                timestamp_ms,
                sequence,
                bids,
                asks,
            } => {
                let update_id = self.next_book_sequence(&symbol, sequence);
                let bid_levels = convert_book_levels(&bids);
                let ask_levels = convert_book_levels(&asks);
                if let Some(cached) = self.cached_books.get_mut(&symbol) {
                    cached.apply_delta(update_id, timestamp_ms, &bid_levels, &ask_levels);
                }

                let cached = self.cached_books.get(&symbol);
                let price_step = self.symbol_tick_sizes.get(&symbol).copied();
                for sub in self.subscribers.values_mut() {
                    if sub.symbol == symbol && sub.book_enabled {
                        if sub.book_needs_resync || !sub.book_synchronized {
                            if let Some(cached) = cached {
                                sub.try_publish_book_image(cached, price_step);
                            }
                            continue;
                        }
                        let mut delta = BookDelta::new(
                            update_id,
                            update_id,
                            bid_levels.clone(),
                            ask_levels.clone(),
                        );
                        if sub.book_synchronized && update_id > sub.book_last_update_id {
                            delta = delta.with_previous_update_id(sub.book_last_update_id);
                        }
                        if sub
                            .book_tx
                            .try_send(DepthEvent::Update {
                                symbol: symbol.clone(),
                                generation: sub.book_generation,
                                event_time_ms: timestamp_ms,
                                delta,
                            })
                            .is_ok()
                        {
                            sub.book_last_update_id = update_id;
                        } else {
                            sub.book_needs_resync = true;
                            sub.book_synchronized = false;
                        }
                    }
                }
            }
            PluginToHostMsg::BookDown { symbol, resyncing } => {
                let status = if resyncing {
                    DepthStatus::Resyncing {
                        reason: DepthResyncReason::SourceRestarted {
                            cause: "plugin_venue_resync",
                        },
                    }
                } else {
                    DepthStatus::Disconnected {
                        error_class: "plugin_venue",
                    }
                };
                self.forget_book(&symbol, &status);
            }
            PluginToHostMsg::OhlcvHistory {
                request_id,
                interval_ms,
                candles,
                is_last,
                incomplete,
                ..
            } => {
                let target_sub = if is_last {
                    self.pending_ohlcv.remove(&request_id).map(|(id, _)| id)
                } else {
                    self.pending_ohlcv.get(&request_id).map(|&(id, _)| id)
                };
                if let Some(sub_id) = target_sub
                    && let Some(sub) = self.subscribers.get(&sub_id)
                {
                    let bars: Vec<Bar> = candles.iter().filter_map(convert_candle).collect();
                    let slice = if is_last {
                        OhlcvSlice::Last {
                            complete: !incomplete,
                        }
                    } else {
                        OhlcvSlice::More
                    };
                    sub.tape.pass(FeedEvent::OhlcvHistory {
                        interval_ms,
                        bars,
                        slice,
                    });
                }
            }
            PluginToHostMsg::HistoryPrepended {
                request_id,
                symbol,
                trades,
                by_trade_id,
                ..
            } => {
                if let Some((sub_id, before_ms, moved)) =
                    self.pending_load_older.remove(&request_id)
                {
                    // Once another page moved the boundary, this one may repeat it.
                    let same_ms = by_trade_id && !moved;
                    let trades = self.older_only(&symbol, trades, before_ms, same_ms);
                    if let Some(first) = trades.first() {
                        // A page still owed to this tab goes in front of this one.
                        for (owner, before_ms, moved) in self.pending_load_older.values_mut() {
                            if *owner == sub_id {
                                *before_ms = first.timestamp_ms.min(*before_ms);
                                *moved = true;
                            }
                        }
                    }
                    let mut local_prev_price: Option<Decimal> = None;
                    let mut local_prev_side: Option<Side> = None;
                    let converted: Vec<Trade> = trades
                        .iter()
                        .map(|t| {
                            self.convert_historical_trade(
                                &symbol,
                                t,
                                &mut local_prev_price,
                                &mut local_prev_side,
                            )
                        })
                        .collect();
                    if let Some(sub) = self.subscribers.get(&sub_id) {
                        sub.tape.pass(FeedEvent::HistoryPrepended(converted));
                    }
                }
            }
            PluginToHostMsg::Notice {
                level,
                symbol,
                headline,
                next_step,
                unlisted,
            } => {
                match level {
                    PluginNoticeLevel::Connected => {
                        self.tape_cache.connected(symbol.as_deref(), true);
                    }
                    PluginNoticeLevel::Reconnecting => {
                        self.tape_cache.connected(symbol.as_deref(), false);
                    }
                    _ => {}
                }
                let notice = convert_notice(level, headline, next_step, unlisted);
                for sub in self.subscribers.values() {
                    if symbol.as_deref().is_none_or(|sym| sym == sub.symbol) {
                        let _ = sub.notices_tx.try_send(notice.clone());
                    }
                }
            }
            PluginToHostMsg::SymbolCapabilities {
                symbol,
                capabilities,
                ..
            } => {
                let caps = FeedCapabilities::from(capabilities);
                self.symbol_caps.insert(symbol.clone(), caps);
                for sub in self.subscribers.values() {
                    if sub.symbol == symbol {
                        sub.caps_tx.send_replace(caps);
                    }
                }
            }
            PluginToHostMsg::DealCounter {
                symbol,
                timestamp_ms,
                deals,
            } => {
                let sample = DealSample {
                    time_ms: timestamp_ms,
                    session_deals: deals,
                };
                for sub in self.subscribers.values_mut() {
                    if sub.symbol == symbol {
                        sub.tape.send(&symbol, FeedEvent::DealCounter(sample));
                    }
                }
            }
            PluginToHostMsg::QuoteReference {
                symbol,
                timestamp_ms,
                prev_close,
                last,
                tick_size,
                day_open,
                valid_from_ms,
                valid_until_ms,
                ..
            } => {
                self.state_venue_last(&symbol, last, timestamp_ms);
                if let Some(tick) = tick_size
                    && tick > Decimal::ZERO
                {
                    self.symbol_tick_sizes.insert(symbol.clone(), tick);
                    let decimals = tick.normalize().scale();
                    for sub in self.subscribers.values() {
                        if sub.symbol == symbol {
                            sub.tape.pass(FeedEvent::PriceDecimals(decimals));
                        }
                    }
                }
                let day_start = timestamp_ms
                    .div_euclid(UTC_DAY_MS)
                    .saturating_mul(UTC_DAY_MS);
                let positive = |price: &Decimal| *price > Decimal::ZERO && timestamp_ms > 0;
                let settled = || {
                    let price = prev_close.filter(positive)?;
                    let day = (day_start, day_start.saturating_add(UTC_DAY_MS));
                    let mut window = (
                        valid_from_ms.unwrap_or(day.0),
                        valid_until_ms.unwrap_or(day.1),
                    );
                    if window.1 <= window.0 {
                        warn!(plugin_id = %self.plugin_id, %symbol, ?window, "quote_reference window ignored: it does not end after it starts");
                        window = day;
                    }
                    Some(DayReference::previous_settlement(price, window.0, window.1))
                };
                let opened = (day_open.filter(positive))
                    .map(|price| DayReference::daily_open(day_start, price));
                if let Some(reference) = opened.or_else(settled) {
                    self.day_references.insert(symbol.clone(), reference);
                    for sub in self.subscribers.values() {
                        if sub.symbol == symbol {
                            sub.tape.pass(FeedEvent::DayReference(Some(reference)));
                        }
                    }
                }
            }
            PluginToHostMsg::Pong { seq } => {
                for awaited in self.ended_tapes.values_mut() {
                    // A later `pong` answers it too: they come in order.
                    awaited.take_if(|awaited| *awaited <= seq);
                }
            }
            PluginToHostMsg::SymbolsList {
                request_id,
                symbols,
                error,
            } => self.answer_symbols(request_id, symbols, error),
            PluginToHostMsg::Hello { .. } => {}
            PluginToHostMsg::ExecAccount { .. }
            | PluginToHostMsg::ExecLink { .. }
            | PluginToHostMsg::ExecStatus { .. }
            | PluginToHostMsg::OrderReport(_)
            | PluginToHostMsg::PositionReport(_)
            | PluginToHostMsg::RequestResult { .. }
            | PluginToHostMsg::FlattenResult { .. }
            | PluginToHostMsg::ExecSnapshot { .. } => {
                debug!(plugin_id = %self.plugin_id, "execution message on a market-data session ignored");
            }
        }
    }

    /// Tell a tab that joins what the quote said of `symbol`: its decimals,
    /// and the day reference unless the tape has left that day.
    fn hand_references(&self, sub_id: u64, symbol: &str) {
        let Some(sub) = self.subscribers.get(&sub_id) else {
            return;
        };
        if let Some(tick) = self.symbol_tick_sizes.get(symbol) {
            sub.tape
                .pass(FeedEvent::PriceDecimals(tick.normalize().scale()));
        }
        let newest = self.newest_print_ms.get(symbol);
        if let Some(&day) = self.day_references.get(symbol)
            && newest.is_none_or(|&ms| ms < day.until_ms)
        {
            sub.tape.pass(FeedEvent::DayReference(Some(day)));
        }
    }

    /// Tell `symbol`'s tabs the last price its quote states, until a live
    /// print answers it: one event a quote would crowd the prints.
    fn state_venue_last(&mut self, symbol: &str, last: Option<Decimal>, at_ms: i64) {
        let Some(price) = last.filter(|price| *price > Decimal::ZERO && at_ms > 0) else {
            return;
        };
        if self.venue_last.get(symbol) == Some(&None) {
            return;
        }
        (self.venue_last).insert(symbol.to_owned(), Some((price, at_ms)));
        for sub in self.subscribers.values().filter(|sub| sub.symbol == symbol) {
            sub.tape.pass(FeedEvent::VenueLast { price, at_ms });
        }
    }

    fn answer_venue_last(&mut self, symbol: &str) {
        match self.venue_last.get_mut(symbol) {
            Some(last) => *last = None,
            None => _ = self.venue_last.insert(symbol.to_owned(), None),
        }
    }

    async fn decrement_tape_refcount(&mut self, symbol: &str) {
        if let Some(count) = self.tape_refcounts.get_mut(symbol) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.tape_refcounts.remove(symbol);
                self.ended_tapes.insert(symbol.to_string(), None);
                self.tape_cache.forget(symbol);
                self.newest_print_ms.remove(symbol);
                self.day_references.remove(symbol);
                self.owed_gaps.remove(symbol);
                let _ = self
                    .writer
                    .send(&HostToPluginMsg::UnsubscribeTape {
                        symbol: symbol.to_string(),
                    })
                    .await;
            }
        }
    }

    async fn decrement_book_refcount(&mut self, symbol: &str) {
        if let Some(count) = self.book_refcounts.get_mut(symbol) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.book_refcounts.remove(symbol);
                self.cached_books.remove(symbol);
                self.book_asks.remove(symbol);
                let _ = self
                    .writer
                    .send(&HostToPluginMsg::UnsubscribeBook {
                        symbol: symbol.to_string(),
                    })
                    .await;
            }
        }
    }

    async fn shutdown_session(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.shutdown(&mut self.writer).await;
        } else {
            let _ = self.writer.send(&HostToPluginMsg::Shutdown).await;
        }
    }

    fn handle_disconnect(&mut self, reason: &str) {
        self.end_candles(None, None);
        self.end_older_pages(None, None);
        // No print will follow to give a gap owed its far side.
        for symbol in std::mem::take(&mut self.owed_gaps).into_keys() {
            self.tell_unbounded_loss(&symbol);
        }
        let notice = PluginNotice::Reconnecting {
            headline: format!("Plugin '{}' disconnected: {reason}", self.plugin_id),
        };
        for sub in self.subscribers.values() {
            let _ = sub.notices_tx.try_send(notice.clone());
        }
    }

    fn allocate_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.saturating_add(1);
        id
    }

    /// Convert tape prints in order, with the deal reading to deliver ahead of them. A batch
    /// yields only its newest reading: a long backfill must not flood the subscriber channel
    /// (its earlier prints then go uncounted, which deal bars say).
    fn convert_prints(
        &mut self,
        symbol: &str,
        wires: &[PluginTradeWire],
    ) -> (Option<DealSample>, Vec<Trade>) {
        let reading = wires
            .iter()
            .filter_map(|wire| self.deal_tally.count(symbol, wire))
            .last();
        let trades = wires
            .iter()
            .map(|t| self.convert_trade(symbol, t))
            .collect();
        (reading, trades)
    }

    /// Send `symbol`'s subscribers the reading, then the prints it stamps.
    fn deliver_prints(
        &mut self,
        symbol: &str,
        reading: Option<DealSample>,
        prints: impl Fn() -> FeedEvent,
    ) {
        for sub in (self.subscribers.values_mut()).filter(|sub| sub.symbol == symbol) {
            if let Some(reading) = reading {
                sub.tape.send(symbol, FeedEvent::DealCounter(reading));
            }
            sub.tape.send(symbol, prints());
        }
    }

    fn convert_trade(&mut self, symbol: &str, wire: &PluginTradeWire) -> Trade {
        let mut prev = self.last_trade_price.get(symbol).copied();
        let mut prev_side = self.last_trade_side.get(symbol).copied();
        let trade = self.convert_historical_trade(symbol, wire, &mut prev, &mut prev_side);
        if let Some(price) = prev {
            self.last_trade_price.insert(symbol.to_string(), price);
        }
        if let Some(side) = prev_side {
            self.last_trade_side.insert(symbol.to_string(), side);
        }
        trade
    }

    /// The prints of an older page that are older than `before_ms`, or with
    /// `same_ms` those stamped it too: the chart holds the rest. A page out of
    /// time order has no place in front of the chart and is refused whole.
    fn older_only(
        &self,
        symbol: &str,
        mut trades: Vec<PluginTradeWire>,
        before_ms: i64,
        same_ms: bool,
    ) -> Vec<PluginTradeWire> {
        let sent = trades.len();
        let ordered = trades.is_sorted_by_key(|trade| trade.timestamp_ms);
        trades.truncate(if ordered {
            trades.partition_point(|trade| {
                trade.timestamp_ms < before_ms || same_ms && trade.timestamp_ms == before_ms
            })
        } else {
            0
        });
        let dropped = sent - trades.len();
        if dropped > 0 {
            warn!(plugin_id = %self.plugin_id, symbol, before_ms, dropped, ordered,
                "older page overlaps the chart or is out of order; prints dropped");
        }
        trades
    }

    fn convert_historical_trade(
        &mut self,
        symbol: &str,
        wire: &PluginTradeWire,
        prev_price: &mut Option<Decimal>,
        prev_side: &mut Option<Side>,
    ) -> Trade {
        let agg_entry = self.trade_agg_ids.entry(symbol.to_string()).or_insert(0);
        *agg_entry = agg_entry.saturating_add(1);
        let agg_id = *agg_entry;

        let side = match wire.side {
            PluginTradeSide::Buy => Side::Buy,
            PluginTradeSide::Sell => Side::Sell,
            PluginTradeSide::Unknown => match *prev_price {
                Some(prev) if wire.price < prev => Side::Sell,
                Some(prev) if wire.price == prev => prev_side.unwrap_or(Side::Buy),
                _ => Side::Buy,
            },
        };
        *prev_price = Some(wire.price);
        *prev_side = Some(side);

        Trade {
            agg_id,
            timestamp_ms: wire.timestamp_ms,
            price: wire.price,
            quantity: wire.quantity,
            side,
        }
    }

    fn next_book_sequence(&mut self, symbol: &str, explicit: Option<u64>) -> u64 {
        let entry = self.book_sequences.entry(symbol.to_string()).or_insert(0);
        if let Some(seq) = explicit {
            *entry = (*entry).max(seq);
            seq
        } else {
            *entry = entry.saturating_add(1);
            *entry
        }
    }
}

/// The symbol of a message that belongs to one tape subscription, the word that
/// its backfill is whole and the link live included.
fn tape_symbol(msg: &PluginToHostMsg) -> Option<&str> {
    match msg {
        PluginToHostMsg::Trade { symbol, .. }
        | PluginToHostMsg::TradesBatch { symbol, .. }
        | PluginToHostMsg::RecoveredTrades { symbol, .. }
        | PluginToHostMsg::TapeBackfill { symbol, .. }
        | PluginToHostMsg::TapeGap { symbol, .. }
        | PluginToHostMsg::DealCounter { symbol, .. }
        | PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Connected,
            symbol: Some(symbol),
            ..
        } => Some(symbol),
        _ => None,
    }
}

fn convert_book_levels(levels: &[PluginBookLevelWire]) -> Vec<BookLevel> {
    levels
        .iter()
        .filter_map(|lvl| BookLevel::new(lvl.price, lvl.quantity).ok())
        .collect()
}

fn convert_candle(candle: &PluginCandleWire) -> Option<Bar> {
    if candle.volume <= Decimal::ZERO {
        return None;
    }
    let (buy_volume, sell_volume) = match (candle.buy_volume, candle.sell_volume) {
        (Some(buy), Some(sell)) => (buy, sell),
        _ => {
            let half = candle.volume / Decimal::from(2);
            (half, candle.volume.saturating_sub(half))
        }
    };
    Some(Bar {
        open_time: candle.open_time_ms,
        close_time: candle.close_time_ms.max(candle.open_time_ms),
        open: candle.open,
        high: candle.high,
        low: candle.low,
        close: candle.close,
        buy_volume,
        sell_volume,
        trade_count: candle.trade_count.unwrap_or(0),
    })
}

fn convert_notice(
    level: PluginNoticeLevel,
    headline: Option<String>,
    next_step: Option<String>,
    unlisted: Option<String>,
) -> PluginNotice {
    match level {
        PluginNoticeLevel::Connected => PluginNotice::Connected,
        PluginNoticeLevel::Working => PluginNotice::Working {
            headline: headline.unwrap_or_default(),
        },
        PluginNoticeLevel::Reconnecting => PluginNotice::Reconnecting {
            headline: headline.unwrap_or_default(),
        },
        PluginNoticeLevel::Attention => PluginNotice::Attention {
            headline: headline.unwrap_or_default(),
            next_step: next_step.unwrap_or_default(),
            unlisted,
        },
        PluginNoticeLevel::Clear => PluginNotice::Clear,
    }
}
