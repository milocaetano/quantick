//! Quantick Provider Plugin Protocol v1 NDJSON wire contracts and Host <-> Cedro bridge loop.
//!
//! Wire types match `crates/sources/src/plugin.rs` byte-for-byte.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tracing::{debug, info, warn};

use crate::book::{BookOutput, OrderBookState, PluginBookLevelWire};
use crate::book_clock::BookClock;
use crate::book_hold::{BookCondition, CrossHold, HoldStep};
use crate::cedro_client::{CedroConfig, CedroConnection, ConnectError};
use crate::coalesce::FillCoalescer;
use crate::protocol::{
    Aggressor, CedroMessage, RawCandle, RawTrade, cmd_fetch_candles, cmd_get_time,
    cmd_subscribe_book, cmd_subscribe_quote, cmd_subscribe_trades, cmd_unsubscribe_book,
    cmd_unsubscribe_quote, cmd_unsubscribe_trades, map_interval_ms_to_candle_period,
    sanitize_request_id, sanitize_symbol,
};
use crate::quote::{DataMode, SymbolQuoteState};
use crate::tape_journal::{self, TapeJournal};
use crate::time::{
    BRT_TO_UTC_OFFSET_MS, CivilDate, brt_date_time_to_utc_ms, parse_candle_timestamp_brt,
    parse_yyyymmddhhmmss_brt,
};

pub const PLUGIN_PROTOCOL_VERSION_V1: u32 = 1;
pub const PLUGIN_ID: &str = "cedro-crystal";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Transport or operator notice level emitted by a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginNoticeLevel {
    Connected,
    Working,
    Reconnecting,
    Attention,
    Clear,
}

/// Capabilities advertised in the Protocol v1 `hello` and `symbol_capabilities` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginCapabilitiesWire {
    pub book_capture: bool,
    pub history_paging: bool,
    pub traded_volume: bool,
    pub deal_counter: bool,
    pub ohlcv_history: bool,
    pub ohlcv_aggressor_split: bool,
    pub native_candle_intervals: bool,
    pub order_routing: bool,
}

impl Default for PluginCapabilitiesWire {
    fn default() -> Self {
        Self {
            book_capture: true,
            history_paging: false,
            traded_volume: true,
            deal_counter: true,
            ohlcv_history: true,
            ohlcv_aggressor_split: false,
            native_candle_intervals: true,
            order_routing: false,
        }
    }
}

/// Wire trade print delivered by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTradeWire {
    pub timestamp_ms: i64,
    pub price: Decimal,
    pub quantity: Decimal,
    #[serde(default)]
    pub side: Aggressor,
    #[serde(default)]
    pub trade_id: Option<String>,
    #[serde(default)]
    pub deal_count: Option<u64>,
}

/// Wire venue-native candle delivered in `ohlcv_history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCandleWire {
    pub open_time_ms: i64,
    pub close_time_ms: i64,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: Decimal,
    #[serde(default)]
    pub buy_volume: Option<Decimal>,
    #[serde(default)]
    pub sell_volume: Option<Decimal>,
    #[serde(default)]
    pub trade_count: Option<u64>,
}

/// Wire symbol descriptor returned in `symbols_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSymbolInfoWire {
    pub symbol: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub tick_size: Option<Decimal>,
}

/// Host -> Plugin Protocol v1 NDJSON messages.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostToPluginMsg {
    Ping {
        seq: u64,
    },
    SubscribeTape {
        symbol: String,
        #[serde(default)]
        backfill_count: Option<usize>,
    },
    UnsubscribeTape {
        symbol: String,
    },
    SubscribeBook {
        symbol: String,
        #[serde(default)]
        depth: Option<u32>,
    },
    UnsubscribeBook {
        symbol: String,
    },
    FetchOhlcv {
        request_id: u64,
        symbol: String,
        interval_ms: i64,
        span_ms: i64,
        #[serde(default)]
        before_ms: Option<i64>,
    },
    LoadOlder {
        request_id: u64,
        symbol: String,
        before_ms: i64,
        count: usize,
    },
    ListSymbols {
        request_id: u64,
        #[serde(default)]
        query: Option<String>,
    },
    Shutdown,
}

/// Plugin -> Host Protocol v1 NDJSON messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginToHostMsg {
    Hello {
        protocol: u32,
        plugin_id: String,
        version: String,
        secret: String,
        #[serde(default)]
        data_mode: DataMode,
        #[serde(default)]
        capabilities: PluginCapabilitiesWire,
    },
    Pong {
        seq: u64,
    },
    Notice {
        level: PluginNoticeLevel,
        #[serde(default)]
        symbol: Option<String>,
        #[serde(default)]
        headline: Option<String>,
        #[serde(default)]
        next_step: Option<String>,
        #[serde(default)]
        unlisted: Option<String>,
    },
    SymbolCapabilities {
        symbol: String,
        #[serde(default)]
        data_mode: DataMode,
        capabilities: PluginCapabilitiesWire,
    },
    TapeBackfill {
        symbol: String,
        trades: Vec<PluginTradeWire>,
        #[serde(default)]
        complete: bool,
    },
    /// Market time inside the backfill no recording covers: Quantick was closed and the
    /// snapshot did not reach back that far. Sent after the backfill it qualifies.
    TapeGap {
        symbol: String,
        from_ms: i64,
        to_ms: i64,
    },
    Trade {
        symbol: String,
        trade: PluginTradeWire,
    },
    BookSnapshot {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        sequence: Option<u64>,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    BookDelta {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        sequence: Option<u64>,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    OhlcvHistory {
        request_id: u64,
        symbol: String,
        interval_ms: i64,
        candles: Vec<PluginCandleWire>,
        #[serde(default)]
        is_last: bool,
    },
    HistoryPrepended {
        request_id: u64,
        symbol: String,
        trades: Vec<PluginTradeWire>,
        #[serde(default)]
        exhausted: bool,
    },
    QuoteReference {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        prev_close: Option<Decimal>,
        #[serde(default)]
        open: Option<Decimal>,
        #[serde(default)]
        high: Option<Decimal>,
        #[serde(default)]
        low: Option<Decimal>,
        #[serde(default)]
        last: Option<Decimal>,
        /// The instrument's minimum price increment: the host sizes the book
        /// heatmap's rows on it (WIN moves in 5-point ticks).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tick_size: Option<Decimal>,
    },
    SymbolsList {
        request_id: u64,
        symbols: Vec<PluginSymbolInfoWire>,
    },
}

impl PluginToHostMsg {
    pub fn hello(secret: String) -> Self {
        Self::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: PLUGIN_ID.to_string(),
            version: PLUGIN_VERSION.to_string(),
            secret,
            data_mode: DataMode::Unknown,
            capabilities: PluginCapabilitiesWire::default(),
        }
    }
}

/// Runtime options for the Host <-> Cedro bridge.
#[derive(Debug, Clone)]
pub struct BridgeOptions {
    pub host_addr: String,
    pub token: String,
    pub default_symbols: Vec<String>,
    pub cedro_config: Option<CedroConfig>,
    pub missing_credentials_notice: Option<String>,
    pub reconnect_delay: Duration,
    /// Where the day tape journal lives; `None` records nothing.
    pub tape_dir: Option<std::path::PathBuf>,
}

struct PendingCandleRequest {
    host_request_id: u64,
    symbol: String,
    interval_ms: i64,
    candles: Vec<PluginCandleWire>,
}

struct BridgeState {
    default_symbols: Vec<String>,
    session_date: Option<CivilDate>,
    global_data_mode: DataMode,
    tape_subs: BTreeSet<String>,
    book_subs: BTreeSet<String>,
    quote_subs: BTreeSet<String>,
    tape_snapshot_done: BTreeSet<String>,
    pending_tape_backfill: BTreeMap<String, Vec<PluginTradeWire>>,
    fills: FillCoalescer,
    books: BTreeMap<String, OrderBookState>,
    /// Books changed since the last flush, published together at `book_flush_at`,
    /// each with its stamp from the moment its first change of the window arrived.
    dirty_books: BTreeMap<String, i64>,
    /// Per symbol, the tape's clock the book is stamped on.
    book_clocks: BTreeMap<String, BookClock>,
    book_flush_at: Option<tokio::time::Instant>,
    book_seq: BTreeMap<String, u64>,
    /// How long each book has been held crossed, and when it may resync.
    book_holds: BTreeMap<String, CrossHold>,
    /// Books being resubscribed: their lines are dropped until the `GTC`
    /// sent after `UBQ` answers (or `book_barrier_at`), so no line of the old
    /// subscription lands in the fresh image.
    book_barrier: BTreeSet<String>,
    book_barrier_at: Option<tokio::time::Instant>,
    /// Books whose resync the host was told about, cleared by the fresh image.
    book_resync_announced: BTreeSet<String>,
    quotes: BTreeMap<String, SymbolQuoteState>,
    published_symbol_modes: BTreeMap<String, DataMode>,
    pending_candles: BTreeMap<String, PendingCandleRequest>,
    next_req_seq: u64,
    locked_out: bool,
    journal: Option<TapeJournal>,
    /// Newest print time the host holds per tape symbol. A resubscribe after a Cedro
    /// reconnect sends only what is past it: the host appends a backfill as it comes.
    host_through_ms: BTreeMap<String, i64>,
}

impl BridgeState {
    fn new(default_symbols: Vec<String>) -> Self {
        Self {
            default_symbols,
            session_date: None,
            global_data_mode: DataMode::Unknown,
            tape_subs: BTreeSet::new(),
            book_subs: BTreeSet::new(),
            quote_subs: BTreeSet::new(),
            tape_snapshot_done: BTreeSet::new(),
            pending_tape_backfill: BTreeMap::new(),
            fills: FillCoalescer::default(),
            books: BTreeMap::new(),
            dirty_books: BTreeMap::new(),
            book_clocks: BTreeMap::new(),
            book_flush_at: None,
            book_seq: BTreeMap::new(),
            book_holds: BTreeMap::new(),
            book_barrier: BTreeSet::new(),
            book_barrier_at: None,
            book_resync_announced: BTreeSet::new(),
            quotes: BTreeMap::new(),
            published_symbol_modes: BTreeMap::new(),
            pending_candles: BTreeMap::new(),
            next_req_seq: 1,
            locked_out: false,
            journal: None,
            host_through_ms: BTreeMap::new(),
        }
    }

    fn effective_session_date(&self, symbol: &str) -> CivilDate {
        if let Some(date) = self.quotes.get(symbol).and_then(|q| q.session_date()) {
            return date;
        }
        if let Some(date) = self.session_date {
            return date;
        }
        current_brt_civil_date()
    }

    fn next_book_seq(&mut self, symbol: &str) -> u64 {
        let entry = self.book_seq.entry(symbol.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        *entry
    }

    fn reset_stream_snapshots_for_reconnect(&mut self) {
        self.tape_snapshot_done.clear();
        self.pending_tape_backfill.clear();
        for book in self.books.values_mut() {
            *book = OrderBookState::new();
        }
        self.book_holds.clear();
        self.book_barrier.clear();
        self.book_barrier_at = None;
    }

    fn next_cedro_req_id(&mut self, host_request_id: u64) -> String {
        let candidate = sanitize_request_id(&format!("R{host_request_id}"));
        if !self.pending_candles.contains_key(&candidate) {
            return candidate;
        }
        let seq = self.next_req_seq;
        self.next_req_seq = self.next_req_seq.saturating_add(1);
        sanitize_request_id(&format!("Q{seq}"))
    }
}

/// Run the full Quantick Host <-> Cedro Crystal PRO bridge until `shutdown` or host disconnect.
pub async fn run_bridge(opts: BridgeOptions) -> Result<(), String> {
    let stream = TcpStream::connect(&opts.host_addr)
        .await
        .map_err(|e| format!("Failed connecting to Quantick host {}: {e}", opts.host_addr))?;
    let _ = stream.set_nodelay(true);

    let (host_read, mut host_write) = stream.into_split();
    let mut host_lines = BufReader::new(host_read).lines();

    // Protocol v1 requires `hello` as the very first NDJSON line.
    send_host_msg(&mut host_write, &PluginToHostMsg::hello(opts.token.clone())).await?;

    let mut state = BridgeState::new(opts.default_symbols.clone());
    state.journal = opts
        .tape_dir
        .clone()
        .map(|dir| TapeJournal::open(dir, Instant::now()));
    let mut cedro_conn: Option<CedroConnection> = None;

    if let Some(notice) = &opts.missing_credentials_notice {
        state.locked_out = true;
        send_host_msg(
            &mut host_write,
            &PluginToHostMsg::Notice {
                level: PluginNoticeLevel::Attention,
                symbol: None,
                headline: Some("Cedro credentials missing".to_string()),
                next_step: Some(notice.clone()),
                unlisted: None,
            },
        )
        .await?;
    } else if let Some(cfg) = &opts.cedro_config {
        cedro_conn = connect_cedro_initial(cfg, &mut state, &mut host_write).await?;
    }

    let mut reconnect_sleep =
        tokio::time::interval(opts.reconnect_delay.max(Duration::from_millis(50)));
    reconnect_sleep.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Consume the immediate first tick.
    reconnect_sleep.tick().await;
    let mut journal_tick = tokio::time::interval(tape_journal::FLUSH_EVERY);
    journal_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        let book_flush_at = state.book_flush_at;
        let book_barrier_at = state.book_barrier_at;
        tokio::select! {
            _ = journal_tick.tick() => {
                if let Some(journal) = state.journal.as_mut()
                    && let Err(err) = journal.flush_due(Instant::now())
                {
                    warn!(error = %err, "Tape journal flush failed");
                }
            }

            () = sleep_until_some(book_flush_at) => {
                flush_books(&mut state, cedro_conn.as_mut(), &mut host_write).await?;
            }

            () = sleep_until_some(book_barrier_at) => {
                warn!("no GTC answer after UBQ; subscribing the fresh book anyway");
                finish_book_resyncs(&mut state, cedro_conn.as_mut()).await;
            }

            host_res = host_lines.next_line() => {
                match host_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<HostToPluginMsg>(trimmed) {
                            Ok(HostToPluginMsg::Shutdown) => {
                                info!("Received shutdown from Quantick host");
                                if let Some(conn) = cedro_conn.take() {
                                    conn.quit_and_close().await;
                                }
                                return Ok(());
                            }
                            Ok(msg) => {
                                handle_host_message(
                                    msg,
                                    &mut state,
                                    &mut cedro_conn,
                                    &mut host_write,
                                ).await?;
                            }
                            Err(err) => {
                                warn!(error = %err, line = %trimmed, "Ignoring malformed Host->Plugin JSON");
                            }
                        }
                    }
                    Ok(None) => {
                        info!("Quantick host closed connection; shutting down Cedro cleanly");
                        if let Some(conn) = cedro_conn.take() {
                            conn.quit_and_close().await;
                        }
                        return Ok(());
                    }
                    Err(err) => {
                        warn!(error = %err, "Quantick host read error; shutting down Cedro cleanly");
                        if let Some(conn) = cedro_conn.take() {
                            conn.quit_and_close().await;
                        }
                        return Err(format!("Host TCP read error: {err}"));
                    }
                }
            }

            cedro_msg = async {
                match cedro_conn.as_mut() {
                    Some(conn) => conn.rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match cedro_msg {
                    Some(msg) => {
                        let action = handle_cedro_message(msg, &mut state, &mut host_write).await?;
                        // Read-batch end: nothing queued behind this line, so a held print leaves now.
                        if cedro_conn.as_ref().is_none_or(|conn| conn.rx.is_empty()) {
                            flush_prints(&mut state, &mut host_write).await?;
                        }
                        match action {
                            CedroLoopAction::Continue => {}
                            CedroLoopAction::BookBarrier => {
                                finish_book_resyncs(&mut state, cedro_conn.as_mut()).await;
                            }
                            CedroLoopAction::StopLockedOut => {
                                state.locked_out = true;
                                if let Some(conn) = cedro_conn.take() {
                                    conn.close_immediately();
                                }
                                flush_pending_candles_empty(&mut state, &mut host_write).await?;
                            }
                            CedroLoopAction::Redirect(target_host) => {
                                if let Some(conn) = cedro_conn.take() {
                                    conn.close_immediately();
                                }
                                flush_pending_candles_empty(&mut state, &mut host_write).await?;
                                if let Some(cfg) = &opts.cedro_config {
                                    cedro_conn = reconnect_to_host(
                                        &target_host,
                                        cfg,
                                        &mut state,
                                        &mut host_write,
                                    ).await?;
                                }
                            }
                        }
                    }
                    None => {
                        warn!("Cedro TCP reader channel closed");
                        if let Some(conn) = cedro_conn.take() {
                            conn.close_immediately();
                        }
                        flush_pending_candles_empty(&mut state, &mut host_write).await?;
                        if !state.locked_out {
                            send_host_msg(
                                &mut host_write,
                                &PluginToHostMsg::Notice {
                                    level: PluginNoticeLevel::Reconnecting,
                                    symbol: None,
                                    headline: Some("Cedro connection dropped".to_string()),
                                    next_step: Some("Reconnecting to Cedro Socket Crystal PRO...".to_string()),
                                    unlisted: None,
                                },
                            ).await?;
                        }
                    }
                }
            }

            _ = reconnect_sleep.tick(), if cedro_conn.is_none() && !state.locked_out && opts.cedro_config.is_some() => {
                if let Some(cfg) = &opts.cedro_config {
                    cedro_conn = connect_cedro_initial(cfg, &mut state, &mut host_write).await?;
                }
            }
        }
    }
}

enum CedroLoopAction {
    Continue,
    /// The `GTC` sent behind a `UBQ` answered: the old book stream is over.
    BookBarrier,
    StopLockedOut,
    Redirect(String),
}

async fn flush_pending_candles_empty(
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    let pending = std::mem::take(&mut state.pending_candles);
    for (_, req) in pending {
        send_host_msg(
            host_write,
            &PluginToHostMsg::OhlcvHistory {
                request_id: req.host_request_id,
                symbol: req.symbol,
                interval_ms: req.interval_ms,
                candles: Vec::new(),
                is_last: true,
            },
        )
        .await?;
    }
    Ok(())
}

async fn connect_cedro_initial(
    cfg: &CedroConfig,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<Option<CedroConnection>, String> {
    match CedroConnection::connect_with_failover(cfg).await {
        Ok(mut conn) => {
            if let Err(err) = conn.send_init_commands().await {
                warn!(error = %err, "Failed sending Cedro init commands");
                drain_pending_server_errors(&mut conn, state, host_write).await?;
                conn.close_immediately();
                return Ok(None);
            }
            if let Err(err) = resubscribe_all(&mut conn, state).await {
                warn!(error = %err, "Failed re-subscribing symbols after Cedro connect");
                drain_pending_server_errors(&mut conn, state, host_write).await?;
                conn.close_immediately();
                return Ok(None);
            }
            Ok(Some(conn))
        }
        Err(ConnectError::AuthLockout { code, detail }) => {
            state.locked_out = true;
            send_host_msg(host_write, &lockout_notice(code, &detail)).await?;
            Ok(None)
        }
        Err(ConnectError::Redirect { host }) => {
            reconnect_to_host(&host, cfg, state, host_write).await
        }
        Err(ConnectError::Transient(reason)) => {
            send_host_msg(
                host_write,
                &PluginToHostMsg::Notice {
                    level: PluginNoticeLevel::Working,
                    symbol: None,
                    headline: Some("Connecting to Cedro Socket Crystal PRO".to_string()),
                    next_step: Some(reason),
                    unlisted: None,
                },
            )
            .await?;
            Ok(None)
        }
    }
}

async fn reconnect_to_host(
    target_host: &str,
    cfg: &CedroConfig,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<Option<CedroConnection>, String> {
    info!(target_host = %target_host, "Reconnecting to Cedro redirected host");
    match CedroConnection::connect_following_redirects(target_host, cfg, 3).await {
        Ok(mut conn) => {
            if let Err(err) = conn.send_init_commands().await {
                warn!(error = %err, "Failed sending Cedro init commands after redirect");
                drain_pending_server_errors(&mut conn, state, host_write).await?;
                conn.close_immediately();
                return Ok(None);
            }
            if let Err(err) = resubscribe_all(&mut conn, state).await {
                warn!(error = %err, "Failed re-subscribing symbols after redirect");
                drain_pending_server_errors(&mut conn, state, host_write).await?;
                conn.close_immediately();
                return Ok(None);
            }
            Ok(Some(conn))
        }
        Err(ConnectError::AuthLockout { code, detail }) => {
            state.locked_out = true;
            send_host_msg(host_write, &lockout_notice(code, &detail)).await?;
            Ok(None)
        }
        Err(ConnectError::Redirect { host }) => {
            warn!(host = %host, "Additional Cedro redirect exhausted hop limit");
            Ok(None)
        }
        Err(ConnectError::Transient(reason)) => {
            send_host_msg(
                host_write,
                &PluginToHostMsg::Notice {
                    level: PluginNoticeLevel::Reconnecting,
                    symbol: None,
                    headline: Some("Cedro redirect reconnect failed".to_string()),
                    next_step: Some(reason),
                    unlisted: None,
                },
            )
            .await?;
            Ok(None)
        }
    }
}

async fn drain_pending_server_errors(
    conn: &mut CedroConnection,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(50), conn.rx.recv()).await
    {
        if let CedroLoopAction::StopLockedOut = handle_cedro_message(msg, state, host_write).await?
        {
            state.locked_out = true;
            break;
        }
    }
    Ok(())
}

async fn resubscribe_all(
    conn: &mut CedroConnection,
    state: &mut BridgeState,
) -> std::io::Result<()> {
    state.reset_stream_snapshots_for_reconnect();
    for sym in &state.quote_subs {
        conn.send_raw(&cmd_subscribe_quote(sym)).await?;
    }
    for sym in &state.tape_subs {
        conn.send_raw(&cmd_subscribe_trades(sym)).await?;
    }
    for sym in &state.book_subs {
        conn.send_raw(&cmd_subscribe_book(sym)).await?;
    }
    Ok(())
}

async fn maybe_unsubscribe_quote(
    sym: &str,
    state: &mut BridgeState,
    cedro_conn: &mut Option<CedroConnection>,
) {
    if !state.tape_subs.contains(sym)
        && !state.book_subs.contains(sym)
        && state.quote_subs.remove(sym)
    {
        state.quotes.remove(sym);
        state.published_symbol_modes.remove(sym);
        if let Some(conn) = cedro_conn.as_mut() {
            let _ = conn.send_raw(&cmd_unsubscribe_quote(sym)).await;
        }
    }
}

async fn handle_host_message(
    msg: HostToPluginMsg,
    state: &mut BridgeState,
    cedro_conn: &mut Option<CedroConnection>,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    match msg {
        HostToPluginMsg::Ping { seq } => {
            send_host_msg(host_write, &PluginToHostMsg::Pong { seq }).await?;
        }
        HostToPluginMsg::ListSymbols { request_id, query } => {
            let q = query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_uppercase);
            let symbols = state
                .default_symbols
                .iter()
                .filter(|s| match &q {
                    Some(needle) => s.to_ascii_uppercase().contains(needle),
                    None => true,
                })
                .map(|s| PluginSymbolInfoWire {
                    symbol: s.clone(),
                    description: None,
                    exchange: Some("B3".to_string()),
                    tick_size: state
                        .quotes
                        .get(s)
                        .and_then(|qs| qs.to_reference(state.global_data_mode).tick_size),
                })
                .collect();
            send_host_msg(
                host_write,
                &PluginToHostMsg::SymbolsList {
                    request_id,
                    symbols,
                },
            )
            .await?;
        }
        HostToPluginMsg::SubscribeTape {
            symbol,
            backfill_count: _,
        } => {
            let sym = sanitize_symbol(&symbol);
            if sym.is_empty() {
                return Ok(());
            }
            let added_quote = state.quote_subs.insert(sym.clone());
            let added_tape = state.tape_subs.insert(sym.clone());
            if added_tape {
                state.tape_snapshot_done.remove(&sym);
                state.pending_tape_backfill.entry(sym.clone()).or_default();
            }
            if let Some(conn) = cedro_conn.as_mut() {
                if added_quote {
                    let _ = conn.send_raw(&cmd_subscribe_quote(&sym)).await;
                }
                if added_tape {
                    let _ = conn.send_raw(&cmd_subscribe_trades(&sym)).await;
                }
            }
        }
        HostToPluginMsg::UnsubscribeTape { symbol } => {
            let sym = sanitize_symbol(&symbol);
            if state.tape_subs.remove(&sym) {
                state.tape_snapshot_done.remove(&sym);
                state.host_through_ms.remove(&sym);
                state.pending_tape_backfill.remove(&sym);
                if let Some(conn) = cedro_conn.as_mut() {
                    let _ = conn.send_raw(&cmd_unsubscribe_trades(&sym)).await;
                }
                maybe_unsubscribe_quote(&sym, state, cedro_conn).await;
            }
        }
        HostToPluginMsg::SubscribeBook { symbol, depth: _ } => {
            let sym = sanitize_symbol(&symbol);
            if sym.is_empty() {
                return Ok(());
            }
            let added_book = state.book_subs.insert(sym.clone());
            if added_book {
                state.books.insert(sym.clone(), OrderBookState::new());
            }
            if let Some(conn) = cedro_conn.as_mut()
                && added_book
            {
                let _ = conn.send_raw(&cmd_subscribe_book(&sym)).await;
            }
        }
        HostToPluginMsg::UnsubscribeBook { symbol } => {
            let sym = sanitize_symbol(&symbol);
            if state.book_subs.remove(&sym) {
                state.books.remove(&sym);
                state.book_seq.remove(&sym);
                state.book_holds.remove(&sym);
                state.book_barrier.remove(&sym);
                state.book_resync_announced.remove(&sym);
                if let Some(conn) = cedro_conn.as_mut() {
                    let _ = conn.send_raw(&cmd_unsubscribe_book(&sym)).await;
                }
                maybe_unsubscribe_quote(&sym, state, cedro_conn).await;
            }
        }
        HostToPluginMsg::FetchOhlcv {
            request_id,
            symbol,
            interval_ms,
            span_ms,
            before_ms: _,
        } => {
            let sym = sanitize_symbol(&symbol);
            let Some(period) = map_interval_ms_to_candle_period(interval_ms) else {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::OhlcvHistory {
                        request_id,
                        symbol: sym,
                        interval_ms,
                        candles: Vec::new(),
                        is_last: true,
                    },
                )
                .await?;
                return Ok(());
            };

            let Some(conn) = cedro_conn.as_mut() else {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::OhlcvHistory {
                        request_id,
                        symbol: sym,
                        interval_ms,
                        candles: Vec::new(),
                        is_last: true,
                    },
                )
                .await?;
                return Ok(());
            };

            let raw_count = if interval_ms > 0 && span_ms > 0 {
                (span_ms / interval_ms).clamp(1, 5_000) as u32
            } else {
                500
            };
            let cedro_req_id = state.next_cedro_req_id(request_id);

            state.pending_candles.insert(
                cedro_req_id.clone(),
                PendingCandleRequest {
                    host_request_id: request_id,
                    symbol: sym.clone(),
                    interval_ms,
                    candles: Vec::new(),
                },
            );

            let cmd = cmd_fetch_candles(&sym, &cedro_req_id, period, raw_count);
            if conn.send_raw(&cmd).await.is_err()
                && let Some(req) = state.pending_candles.remove(&cedro_req_id)
            {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::OhlcvHistory {
                        request_id: req.host_request_id,
                        symbol: req.symbol,
                        interval_ms: req.interval_ms,
                        candles: Vec::new(),
                        is_last: true,
                    },
                )
                .await?;
            }
        }
        HostToPluginMsg::LoadOlder {
            request_id,
            symbol,
            before_ms: _,
            count: _,
        } => {
            // `history_paging` capability is false; respond honestly with empty exhausted batch.
            send_host_msg(
                host_write,
                &PluginToHostMsg::HistoryPrepended {
                    request_id,
                    symbol: sanitize_symbol(&symbol),
                    trades: Vec::new(),
                    exhausted: true,
                },
            )
            .await?;
        }
        HostToPluginMsg::Shutdown => {}
    }
    Ok(())
}

async fn handle_cedro_message(
    msg: CedroMessage,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<CedroLoopAction, String> {
    if !matches!(msg, CedroMessage::TradeAdd(_)) {
        flush_prints(state, host_write).await?;
    }
    match msg {
        CedroMessage::Empty | CedroMessage::Connected => {}

        CedroMessage::ServerTime { raw } => {
            if let Some((date, _)) = parse_yyyymmddhhmmss_brt(&raw) {
                state.session_date = Some(date);
                debug!(session_date = %date.to_yyyymmdd(), "Updated session date from Cedro GTC");
            }
            if !state.book_barrier.is_empty() {
                return Ok(CedroLoopAction::BookBarrier);
            }
        }

        CedroMessage::Warning { severity, message } => {
            if matches!(severity, Some(8) | Some(10)) {
                warn!(severity = ?severity, msg = %message, "Cedro high-severity system warning");
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::Notice {
                        level: PluginNoticeLevel::Attention,
                        symbol: None,
                        headline: Some(format!(
                            "Cedro system warning (severity {})",
                            severity.unwrap_or(0)
                        )),
                        next_step: Some(message),
                        unlisted: None,
                    },
                )
                .await?;
            } else {
                info!(severity = ?severity, msg = %message, "Cedro system warning");
            }
        }

        CedroMessage::Permission { raw, mode } => {
            debug!(raw = %raw, mode = ?mode, "Received Cedro GUP PM permission");
            if mode != DataMode::Unknown {
                state.global_data_mode = mode;
            }
            if mode == DataMode::Delay {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::Notice {
                        level: PluginNoticeLevel::Working,
                        symbol: None,
                        headline: Some("Cedro delayed market data".to_string()),
                        next_step: Some(
                            "Account permission is Delay (15-minute exchange delay, not real-time)."
                                .to_string(),
                        ),
                        unlisted: None,
                    },
                )
                .await?;
            }
        }

        CedroMessage::Redirect { host } => {
            info!(host = %host, "Cedro issued E:12 redirect");
            return Ok(CedroLoopAction::Redirect(host));
        }

        CedroMessage::AuthLockoutError { code, detail } => {
            warn!(code = code, detail = %detail, "Cedro anti-lockout error; stopping auto-reconnect");
            send_host_msg(host_write, &lockout_notice(code, &detail)).await?;
            return Ok(CedroLoopAction::StopLockedOut);
        }

        CedroMessage::Error { code, detail } => {
            warn!(code = code, detail = %detail, "Cedro protocol error");
        }

        CedroMessage::TradeAdd(raw) => {
            let date = state.effective_session_date(&raw.symbol);
            let wire = raw_trade_to_wire(&raw, date);
            if let Some(print) = state.fills.push(&raw.symbol, wire) {
                route_print(raw.symbol, print, state, host_write).await?;
            }
        }

        CedroMessage::TradeSnapshotEnd { symbol } => {
            state.tape_snapshot_done.insert(symbol.clone());
            let snapshot = state
                .pending_tape_backfill
                .remove(&symbol)
                .unwrap_or_default();
            let (trades, gaps) = journal_snapshot(state, &symbol, snapshot);
            if let Some(last) = trades.last() {
                state
                    .host_through_ms
                    .insert(symbol.clone(), last.timestamp_ms);
            }
            send_host_msg(
                host_write,
                &PluginToHostMsg::TapeBackfill {
                    symbol: symbol.clone(),
                    trades,
                    complete: true,
                },
            )
            .await?;
            for gap in gaps {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::TapeGap {
                        symbol: symbol.clone(),
                        from_ms: gap.from_ms,
                        to_ms: gap.to_ms,
                    },
                )
                .await?;
            }
            // The symbol's stream is live from here. The host keeps the tab's
            // link at "connecting", ignores arrivals for the tape's age and
            // pauses new entries until it hears `connected`. Per symbol, so a
            // symbol subscribed later, or re-subscribed after a reconnect,
            // gets its own.
            send_host_msg(
                host_write,
                &PluginToHostMsg::Notice {
                    level: PluginNoticeLevel::Connected,
                    symbol: Some(symbol),
                    headline: None,
                    next_step: None,
                    unlisted: None,
                },
            )
            .await?;
        }

        CedroMessage::TradeCancel {
            symbol,
            trade_id,
            raw,
        } => {
            info!(symbol = %symbol, trade_id = %trade_id, raw = %raw, "Cedro trade cancellation notice (not fabricated)");
        }

        CedroMessage::TradeReset { symbol } => {
            info!(symbol = %symbol, "Cedro trade reset notice");
        }

        CedroMessage::BookAdd(entry) => {
            let symbol = entry.symbol.clone();
            defer_book(state, &symbol, |book| book.apply_add(&entry));
        }

        CedroMessage::BookUpdate(entry) => {
            let symbol = entry.symbol.clone();
            defer_book(state, &symbol, |book| book.apply_update(&entry));
        }

        CedroMessage::BookMove {
            old_position,
            entry,
        } => {
            let symbol = entry.symbol.clone();
            defer_book(state, &symbol, |book| book.apply_move(old_position, &entry));
        }

        CedroMessage::BookDelete { symbol, kind } => {
            defer_book(state, &symbol, |book| book.apply_delete(&kind));
        }

        CedroMessage::BookSnapshotEnd { symbol } => {
            defer_book(state, &symbol, |book| book.apply_snapshot_end());
        }

        CedroMessage::BookUnreadable { symbol, raw } => {
            warn!(symbol = %symbol, raw = %raw, "unreadable Cedro book line: positions after it are unreliable");
            defer_book(state, &symbol, |book| {
                book.mark_unreadable();
                None
            });
        }

        CedroMessage::Candle(raw) => {
            if let Some(pending) = state.pending_candles.get_mut(&raw.request_id)
                && let Some(wire) = raw_candle_to_wire(&raw, pending.interval_ms)
            {
                pending.candles.push(wire);
            }
        }

        CedroMessage::CandleEnd {
            symbol: _,
            request_id,
        } => {
            if let Some(pending) = state.pending_candles.remove(&request_id) {
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::OhlcvHistory {
                        request_id: pending.host_request_id,
                        symbol: pending.symbol,
                        interval_ms: pending.interval_ms,
                        candles: pending.candles,
                        is_last: true,
                    },
                )
                .await?;
            }
        }

        CedroMessage::Quote {
            symbol,
            time,
            fields,
        } => {
            let quote_state = state
                .quotes
                .entry(symbol.clone())
                .or_insert_with(|| SymbolQuoteState::new(symbol.clone()));
            quote_state.merge(&fields);
            if let Some(date) = quote_state.session_date() {
                state.session_date = Some(date);
            }
            let reference = quote_state.to_reference(state.global_data_mode);
            if reference.tick_size.is_none() {
                debug!(symbol = %symbol, "quote carries no tick size (fields 110 and 112 empty)");
            }
            let date = state.effective_session_date(&symbol);
            let timestamp_ms = brt_date_time_to_utc_ms(date, &time).unwrap_or_else(now_utc_ms);

            if reference.data_mode != DataMode::Unknown
                && state.published_symbol_modes.get(&symbol) != Some(&reference.data_mode)
            {
                state
                    .published_symbol_modes
                    .insert(symbol.clone(), reference.data_mode);
                send_host_msg(
                    host_write,
                    &PluginToHostMsg::SymbolCapabilities {
                        symbol: symbol.clone(),
                        data_mode: reference.data_mode,
                        capabilities: PluginCapabilitiesWire::default(),
                    },
                )
                .await?;
            }

            send_host_msg(
                host_write,
                &PluginToHostMsg::QuoteReference {
                    symbol,
                    timestamp_ms,
                    prev_close: reference.prev_close,
                    open: reference.open,
                    high: reference.high,
                    low: reference.low,
                    last: reference.last,
                    tick_size: reference.tick_size,
                },
            )
            .await?;
        }

        CedroMessage::Unknown(line) => {
            debug!(line = %line, "Unrecognized Cedro line ignored");
        }
    }

    Ok(CedroLoopAction::Continue)
}

/// How long book changes gather before one diff a symbol goes to the host.
/// Under a frame at 60 Hz; caps book messages near 60 a second whatever
/// Cedro's line rate, so the host's depth pipeline never queues behind it.
const BOOK_FLUSH_INTERVAL: Duration = Duration::from_millis(16);

fn defer_book(
    state: &mut BridgeState,
    symbol: &str,
    apply: impl FnOnce(&mut OrderBookState) -> Option<BookOutput>,
) {
    if state.book_barrier.contains(symbol) {
        return;
    }
    let book = match state.books.get_mut(symbol) {
        Some(book) => book,
        None => state.books.entry(symbol.to_string()).or_default(),
    };
    book.defer_output();
    // Deferred: always `None`; the flush publishes the net change.
    let _ = apply(book);
    if !state.dirty_books.contains_key(symbol) {
        let stamp = state
            .book_clocks
            .entry(symbol.to_string())
            .or_default()
            .stamp(Instant::now(), now_utc_ms());
        state.dirty_books.insert(symbol.to_string(), stamp);
    }
    if state.book_flush_at.is_none() {
        state.book_flush_at = Some(tokio::time::Instant::now() + BOOK_FLUSH_INTERVAL);
    }
}

/// The tick to state beside a symbol's first book image when Cedro stated
/// none. The host sizes its liquidity rows from the tick sent with that image;
/// without one WIN's 5-point grid was guessed at 2 points and every other row
/// stayed empty. Read off the book's own price grid, never invented.
fn inferred_tick(state: &BridgeState, symbol: &str) -> Option<Decimal> {
    let book = state.books.get(symbol)?;
    if !book.snapshot_waiting() {
        return None;
    }
    let stated = state
        .quotes
        .get(symbol)
        .and_then(|quote| quote.to_reference(state.global_data_mode).tick_size);
    if stated.is_some() {
        return None;
    }
    let grid = book.price_grid();
    if grid.is_none() {
        warn!(symbol = %symbol, "no tick size: Cedro stated none and the book is too thin to read one");
    }
    grid
}

async fn flush_books(
    state: &mut BridgeState,
    mut cedro_conn: Option<&mut CedroConnection>,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    state.book_flush_at = None;
    let mut resyncs = Vec::new();
    for (symbol, timestamp_ms) in std::mem::take(&mut state.dirty_books) {
        if let Some(tick) = inferred_tick(state, &symbol) {
            info!(symbol = %symbol, tick = %tick, "tick size read off the book's price grid");
            send_host_msg(
                host_write,
                &PluginToHostMsg::QuoteReference {
                    symbol: symbol.clone(),
                    timestamp_ms: now_utc_ms(),
                    prev_close: None,
                    open: None,
                    high: None,
                    low: None,
                    last: None,
                    tick_size: Some(tick),
                },
            )
            .await?;
        }
        if observe_hold(state, &symbol) {
            resyncs.push(symbol.clone());
        }
        let output = state
            .books
            .get_mut(&symbol)
            .and_then(OrderBookState::take_output);
        if let Some(output) = output {
            let image = matches!(output, BookOutput::Snapshot { .. });
            if image {
                let stated = state
                    .quotes
                    .get(&symbol)
                    .and_then(|quote| quote.to_reference(state.global_data_mode).tick_size);
                info!(symbol = %symbol, stated_tick = ?stated, "publishing book image");
            }
            let seq = state.next_book_seq(&symbol);
            emit_book_output(symbol.clone(), seq, timestamp_ms, output, host_write).await?;
            // The fresh image ends the resync the host was told about; a
            // delayed-data notice it would clear is not overwritten.
            if image
                && state.book_resync_announced.remove(&symbol)
                && state.global_data_mode != DataMode::Delay
            {
                send_host_msg(
                    host_write,
                    &symbol_notice(&symbol, PluginNoticeLevel::Clear, None),
                )
                .await?;
            }
        }
    }
    for symbol in resyncs {
        start_book_resync(state, cedro_conn.as_deref_mut(), &symbol, host_write).await?;
    }
    Ok(())
}

/// Release every print the coalescer holds: on a non-trade message and at each read-batch end.
async fn flush_prints(
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    for (symbol, print) in state.fills.drain() {
        route_print(symbol, print, state, host_write).await?;
    }
    Ok(())
}

/// Merge `symbol`'s snapshot with today's journal: the backfill to send, oldest first, and
/// every stretch no recording covers. Snapshot prints the journal lacked are appended to it.
/// Without a journal, or when it fails, the snapshot goes out as it came.
///
/// A resubscribe after a Cedro reconnect, to a host that already holds the tape through
/// `host_through_ms`, sends only the prints past that point and only a gap found now.
fn journal_snapshot(
    state: &mut BridgeState,
    symbol: &str,
    snapshot: Vec<PluginTradeWire>,
) -> (Vec<PluginTradeWire>, Vec<tape_journal::TapeGap>) {
    let date = state.effective_session_date(symbol);
    let through = state.host_through_ms.get(symbol).copied();
    let unjournaled = |snapshot: Vec<PluginTradeWire>| match through {
        Some(ms) => snapshot
            .into_iter()
            .filter(|p| p.timestamp_ms > ms)
            .collect(),
        None => snapshot,
    };
    let Some(journal) = state.journal.as_mut() else {
        return (unjournaled(snapshot), Vec::new());
    };
    let recorded = match journal.load(date, symbol) {
        Ok(recorded) => recorded,
        Err(err) => {
            warn!(symbol = %symbol, error = %err, "Tape journal read failed; sending the snapshot alone");
            return (unjournaled(snapshot), Vec::new());
        }
    };
    let merged = tape_journal::merge(recorded, snapshot);
    let now = Instant::now();
    let written = merged
        .unrecorded
        .iter()
        .try_for_each(|print| journal.append(date, symbol, print, now))
        .and_then(|()| match merged.new_gap {
            Some(gap) => journal.record_gap(date, symbol, gap),
            None => Ok(()),
        })
        .and_then(|()| journal.flush_all(now));
    if let Err(err) = written {
        warn!(symbol = %symbol, error = %err, "Tape journal write failed");
    }
    info!(
        symbol = %symbol,
        backfill = merged.trades.len(),
        from_snapshot = merged.unrecorded.len(),
        gaps = merged.gaps.len(),
        resend = through.is_some(),
        "Merged the tape snapshot with the day journal"
    );
    match through {
        // The journal holds every print the host was sent, so what it lacked is new to the host.
        Some(ms) => (
            merged
                .unrecorded
                .into_iter()
                .filter(|p| p.timestamp_ms >= ms)
                .collect(),
            merged.new_gap.into_iter().collect(),
        ),
        None => (merged.trades, merged.gaps),
    }
}

/// Look at `symbol`'s book through its crossed hold; logs entering and
/// leaving the hold, and answers whether the book must be resubscribed.
fn observe_hold(state: &mut BridgeState, symbol: &str) -> bool {
    let Some(book) = state.books.get(symbol) else {
        return false;
    };
    if !book.is_snapshot_complete() && !book.is_unreadable() {
        return false;
    }
    let condition = BookCondition {
        crossed: book.is_crossed(),
        unreadable: book.is_unreadable(),
        auction: state
            .quotes
            .get(symbol)
            .is_some_and(SymbolQuoteState::in_auction),
    };
    let (best_bid, best_ask) = book.best_bid_ask();
    let hold = state.book_holds.entry(symbol.to_string()).or_default();
    match hold.observe(condition, Instant::now()) {
        HoldStep::Steady => false,
        HoldStep::Entered => {
            info!(symbol = %symbol, best_bid = ?best_bid, best_ask = ?best_ask, auction = condition.auction, "book crossed: holding its output");
            false
        }
        HoldStep::Left { held } => {
            info!(symbol = %symbol, best_bid = ?best_bid, best_ask = ?best_ask, held_ms = held.as_millis(), "book uncrossed: publishing again");
            false
        }
        HoldStep::Resync(reason) => {
            warn!(symbol = %symbol, best_bid = ?best_bid, best_ask = ?best_ask, reason = ?reason, "book image is stale: resubscribing it");
            true
        }
    }
}

/// Drop `symbol`'s book and unsubscribe it; the `GTC` behind the `UBQ` marks
/// where the old stream ends ([`finish_book_resyncs`] subscribes it again).
/// The host keeps the last image, labelled stale by a notice until the fresh
/// one replaces it whole.
async fn start_book_resync(
    state: &mut BridgeState,
    cedro_conn: Option<&mut CedroConnection>,
    symbol: &str,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    let Some(conn) = cedro_conn else {
        return Ok(());
    };
    if !state.book_subs.contains(symbol) {
        return Ok(());
    }
    state
        .books
        .insert(symbol.to_string(), OrderBookState::new());
    state.dirty_books.remove(symbol);
    state.book_barrier.insert(symbol.to_string());
    state
        .book_barrier_at
        .get_or_insert_with(|| tokio::time::Instant::now() + BOOK_BARRIER_TIMEOUT);
    let _ = conn.send_raw(&cmd_unsubscribe_book(symbol)).await;
    let _ = conn.send_raw(cmd_get_time()).await;
    state.book_resync_announced.insert(symbol.to_string());
    send_host_msg(
        host_write,
        &symbol_notice(
            symbol,
            PluginNoticeLevel::Working,
            Some("Cedro book went stale; downloading it again".to_string()),
        ),
    )
    .await
}

/// The old book streams are over: subscribe every book awaiting a resync.
async fn finish_book_resyncs(
    state: &mut BridgeState,
    mut cedro_conn: Option<&mut CedroConnection>,
) {
    state.book_barrier_at = None;
    for symbol in std::mem::take(&mut state.book_barrier) {
        if !state.book_subs.contains(&symbol) {
            continue;
        }
        state.books.insert(symbol.clone(), OrderBookState::new());
        if let Some(conn) = cedro_conn.as_deref_mut() {
            info!(symbol = %symbol, "subscribing the book again");
            let _ = conn.send_raw(&cmd_subscribe_book(&symbol)).await;
        }
    }
}

/// The longest wait for the `GTC` answer behind a `UBQ`.
const BOOK_BARRIER_TIMEOUT: Duration = Duration::from_secs(2);

fn symbol_notice(
    symbol: &str,
    level: PluginNoticeLevel,
    headline: Option<String>,
) -> PluginToHostMsg {
    PluginToHostMsg::Notice {
        level,
        symbol: Some(symbol.to_string()),
        headline,
        next_step: None,
        unlisted: None,
    }
}

async fn sleep_until_some(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Send a print live once the symbol's tape snapshot ended; until then it joins the backfill.
async fn route_print(
    symbol: String,
    print: PluginTradeWire,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    if state.tape_snapshot_done.contains(&symbol) {
        // A live print: a held cross is no auction any more.
        if let Some(hold) = state.book_holds.get_mut(&symbol) {
            hold.note_trade();
        }
        state
            .book_clocks
            .entry(symbol.clone())
            .or_default()
            .note_print(print.timestamp_ms, Instant::now());
        let date = state.effective_session_date(&symbol);
        let through = state
            .host_through_ms
            .entry(symbol.clone())
            .or_insert(i64::MIN);
        *through = (*through).max(print.timestamp_ms);
        if let Some(journal) = state.journal.as_mut()
            && let Err(err) = journal.append(date, &symbol, &print, Instant::now())
        {
            warn!(symbol = %symbol, error = %err, "Tape journal append failed");
        }
        let msg = PluginToHostMsg::Trade {
            symbol,
            trade: print,
        };
        return send_host_msg(host_write, &msg).await;
    }
    state
        .pending_tape_backfill
        .entry(symbol)
        .or_default()
        .push(print);
    Ok(())
}

async fn emit_book_output(
    symbol: String,
    sequence: u64,
    timestamp_ms: i64,
    output: BookOutput,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    let msg = match output {
        BookOutput::Snapshot { bids, asks } => PluginToHostMsg::BookSnapshot {
            symbol,
            timestamp_ms,
            sequence: Some(sequence),
            bids,
            asks,
        },
        BookOutput::Delta { bids, asks } => PluginToHostMsg::BookDelta {
            symbol,
            timestamp_ms,
            sequence: Some(sequence),
            bids,
            asks,
        },
    };
    send_host_msg(host_write, &msg).await
}

fn raw_trade_to_wire(raw: &RawTrade, session_date: CivilDate) -> PluginTradeWire {
    let timestamp_ms = brt_date_time_to_utc_ms(session_date, &raw.time).unwrap_or_else(now_utc_ms);
    PluginTradeWire {
        timestamp_ms,
        price: raw.price.normalize(),
        quantity: raw.qty.normalize(),
        side: raw.aggressor,
        trade_id: non_empty(&raw.trade_id),
        deal_count: Some(1),
    }
}

fn raw_candle_to_wire(raw: &RawCandle, interval_ms: i64) -> Option<PluginCandleWire> {
    let open_time_ms = parse_candle_timestamp_brt(&raw.timestamp_brt)?;
    let close_time_ms = open_time_ms
        .saturating_add(interval_ms.max(1))
        .saturating_sub(1);
    Some(PluginCandleWire {
        open_time_ms,
        close_time_ms,
        open: raw.open.normalize(),
        high: raw.high.normalize(),
        low: raw.low.normalize(),
        close: raw.close.normalize(),
        volume: raw.volume_qty.normalize(),
        buy_volume: None,
        sell_volume: None,
        trade_count: Some(raw.trades),
    })
}

fn non_empty(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn lockout_notice(code: u32, detail: &str) -> PluginToHostMsg {
    let reason = match code {
        6 => "duplicate login on the same server",
        7 => "session permission lost or invalid login",
        8 => "duplicate login on another server",
        9 => "account access denied or permission revoked",
        _ => "authentication error",
    };
    let next_step = if detail.is_empty() {
        format!(
            "Auto-reconnect stopped immediately to protect your account from lockout ({reason}). Close other sessions before reconnecting."
        )
    } else {
        format!(
            "Auto-reconnect stopped immediately to protect your account from lockout ({reason}: {detail}). Close other sessions before reconnecting."
        )
    };
    PluginToHostMsg::Notice {
        level: PluginNoticeLevel::Attention,
        symbol: None,
        headline: Some(format!("Cedro authentication error E:{code}")),
        next_step: Some(next_step),
        unlisted: None,
    }
}

async fn send_host_msg(
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
    msg: &PluginToHostMsg,
) -> Result<(), String> {
    let mut line = serde_json::to_string(msg)
        .map_err(|e| format!("Failed serializing Plugin->Host JSON: {e}"))?;
    line.push('\n');
    host_write
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("Failed writing to Quantick host TCP stream: {e}"))?;
    host_write
        .flush()
        .await
        .map_err(|e| format!("Failed flushing Quantick host TCP stream: {e}"))?;
    Ok(())
}

fn now_utc_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn current_brt_civil_date() -> CivilDate {
    let brt_ms = now_utc_ms().saturating_sub(BRT_TO_UTC_OFFSET_MS);
    let days = brt_ms.div_euclid(86_400_000);
    // Howard Hinnant civil-from-days inverse.
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    CivilDate::new(year, m as u8, d as u8).unwrap_or(CivilDate {
        year: 1970,
        month: 1,
        day: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_message_matches_canonical_protocol_v1_contract() {
        let msg = PluginToHostMsg::hello("deadbeef".to_string());
        let val = serde_json::to_value(&msg).unwrap();
        assert_eq!(val["type"], "hello");
        assert_eq!(val["protocol"], 1);
        assert_eq!(val["plugin_id"], "cedro-crystal");
        assert_eq!(val["version"], "0.1.0");
        assert_eq!(val["secret"], "deadbeef");
        assert_eq!(val["data_mode"], "unknown");
        assert_eq!(val["capabilities"]["book_capture"], true);
        assert_eq!(val["capabilities"]["history_paging"], false);
        assert_eq!(val["capabilities"]["traded_volume"], true);
        assert_eq!(val["capabilities"]["deal_counter"], true);
        assert_eq!(val["capabilities"]["ohlcv_history"], true);
        assert_eq!(val["capabilities"]["ohlcv_aggressor_split"], false);
        assert_eq!(val["capabilities"]["native_candle_intervals"], true);
        assert_eq!(val["capabilities"]["order_routing"], false);
    }
}
