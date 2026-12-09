//! Quantick Provider Plugin Protocol v1 NDJSON wire contracts and Host <-> Cedro bridge loop.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tracing::{debug, info, warn};

use crate::book::{BookOutput, OrderBookState};
use crate::cedro_client::{CedroConfig, CedroConnection, ConnectError};
use crate::protocol::{
    Aggressor, CedroMessage, RawCandle, RawTrade, cmd_fetch_candles, cmd_subscribe_book,
    cmd_subscribe_quote, cmd_subscribe_trades, cmd_unsubscribe_book, cmd_unsubscribe_trades,
    map_candle_period, sanitize_request_id, sanitize_symbol,
};
use crate::quote::{DataMode, QuoteReference, SymbolQuoteState};
use crate::time::{
    BRT_TO_UTC_OFFSET_MS, CivilDate, brt_date_time_to_utc_ms, parse_candle_timestamp_brt,
    parse_yyyymmddhhmmss_brt,
};

pub const PROTOCOL_SCHEMA_VERSION: u32 = 1;
pub const PLUGIN_ID: &str = "cedro-crystal";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Capabilities advertised in the Protocol v1 `hello` message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCapabilities {
    pub book_capture: bool,
    pub history_paging: bool,
    pub traded_volume: bool,
    pub deal_counter: bool,
    pub ohlcv_history: bool,
    pub ohlcv_aggressor_split: bool,
    pub native_candle_intervals: bool,
    pub order_routing: bool,
}

impl Default for PluginCapabilities {
    fn default() -> Self {
        Self {
            book_capture: true,
            history_paging: false,
            traded_volume: true,
            deal_counter: false,
            ohlcv_history: true,
            ohlcv_aggressor_split: false,
            native_candle_intervals: true,
            order_routing: false,
        }
    }
}

/// Severity level for Protocol v1 `notice` messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Working,
    Attention,
}

/// Trade payload on the Quantick Provider Plugin Protocol v1 wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireTrade {
    pub symbol: String,
    pub ts_ms: i64,
    pub price: String,
    pub qty: String,
    pub aggressor: Aggressor,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trade_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buy_broker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sell_broker: Option<String>,
}

/// OHLCV candle payload on the Quantick Provider Plugin Protocol v1 wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireCandle {
    pub ts_ms: i64,
    pub open: String,
    pub high: String,
    pub low: String,
    pub close: String,
    pub volume: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trades: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub financial_volume: Option<String>,
}

/// Host -> Plugin Protocol v1 NDJSON messages.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostMessage {
    Ping {
        #[serde(default)]
        id: Option<String>,
    },
    SubscribeTape {
        symbol: String,
    },
    UnsubscribeTape {
        symbol: String,
    },
    SubscribeBook {
        symbol: String,
    },
    UnsubscribeBook {
        symbol: String,
    },
    FetchOhlcv {
        symbol: String,
        interval: String,
        #[serde(default)]
        request_id: Option<String>,
        #[serde(default)]
        limit: Option<u32>,
        #[serde(default)]
        count: Option<u32>,
    },
    LoadOlder {
        symbol: String,
        #[serde(default)]
        request_id: Option<String>,
    },
    ListSymbols,
    Shutdown,
}

/// Plugin -> Host Protocol v1 NDJSON messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginMessage {
    Hello {
        schema: u32,
        plugin_id: String,
        version: String,
        token: String,
        capabilities: PluginCapabilities,
        data_mode: DataMode,
    },
    Pong {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Notice {
        level: NoticeLevel,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
    },
    TapeBackfill {
        symbol: String,
        trades: Vec<WireTrade>,
    },
    Trade(WireTrade),
    BookSnapshot {
        symbol: String,
        ts_ms: i64,
        bids: Vec<[String; 2]>,
        asks: Vec<[String; 2]>,
    },
    BookDelta {
        symbol: String,
        ts_ms: i64,
        bids: Vec<[String; 2]>,
        asks: Vec<[String; 2]>,
    },
    OhlcvHistory {
        symbol: String,
        request_id: String,
        interval: String,
        candles: Vec<WireCandle>,
        is_last: bool,
    },
    HistoryPrepended {
        symbol: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        request_id: Option<String>,
        candles: Vec<WireCandle>,
        has_more: bool,
    },
    QuoteReference(QuoteReference),
    SymbolsList {
        symbols: Vec<String>,
    },
}

impl PluginMessage {
    pub fn hello(token: String) -> Self {
        Self::Hello {
            schema: PROTOCOL_SCHEMA_VERSION,
            plugin_id: PLUGIN_ID.to_string(),
            version: PLUGIN_VERSION.to_string(),
            token,
            capabilities: PluginCapabilities::default(),
            data_mode: DataMode::Unknown,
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
}

struct PendingCandleRequest {
    host_request_id: String,
    interval: String,
    candles: Vec<WireCandle>,
}

struct BridgeState {
    default_symbols: Vec<String>,
    session_date: Option<CivilDate>,
    global_data_mode: DataMode,
    tape_subs: BTreeSet<String>,
    book_subs: BTreeSet<String>,
    quote_subs: BTreeSet<String>,
    tape_snapshot_done: BTreeSet<String>,
    pending_tape_backfill: BTreeMap<String, Vec<WireTrade>>,
    books: BTreeMap<String, OrderBookState>,
    quotes: BTreeMap<String, SymbolQuoteState>,
    pending_candles: BTreeMap<String, PendingCandleRequest>,
    next_req_seq: u64,
    locked_out: bool,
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
            books: BTreeMap::new(),
            quotes: BTreeMap::new(),
            pending_candles: BTreeMap::new(),
            next_req_seq: 1,
            locked_out: false,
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

    fn reset_stream_snapshots_for_reconnect(&mut self) {
        self.tape_snapshot_done.clear();
        self.pending_tape_backfill.clear();
        for book in self.books.values_mut() {
            *book = OrderBookState::new();
        }
    }

    fn next_cedro_req_id(&mut self, host_request_id: Option<&str>) -> String {
        if let Some(raw) = host_request_id {
            let clean = sanitize_request_id(raw);
            if !self.pending_candles.contains_key(&clean) {
                return clean;
            }
        }
        let seq = self.next_req_seq;
        self.next_req_seq = self.next_req_seq.saturating_add(1);
        format!("r{seq}")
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
    send_host_msg(&mut host_write, &PluginMessage::hello(opts.token.clone())).await?;

    let mut state = BridgeState::new(opts.default_symbols.clone());
    let mut cedro_conn: Option<CedroConnection> = None;

    if let Some(notice) = &opts.missing_credentials_notice {
        state.locked_out = true;
        send_host_msg(
            &mut host_write,
            &PluginMessage::Notice {
                level: NoticeLevel::Attention,
                message: notice.clone(),
                symbol: None,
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

    loop {
        tokio::select! {
            host_res = host_lines.next_line() => {
                match host_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match serde_json::from_str::<HostMessage>(trimmed) {
                            Ok(HostMessage::Shutdown) => {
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
                        match action {
                            CedroLoopAction::Continue => {}
                            CedroLoopAction::StopLockedOut => {
                                state.locked_out = true;
                                if let Some(conn) = cedro_conn.take() {
                                    conn.close_immediately();
                                }
                            }
                            CedroLoopAction::Redirect(target_host) => {
                                if let Some(conn) = cedro_conn.take() {
                                    conn.close_immediately();
                                }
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
                        if !state.locked_out {
                            send_host_msg(
                                &mut host_write,
                                &PluginMessage::Notice {
                                    level: NoticeLevel::Working,
                                    message: "Cedro connection dropped; attempting reconnect".to_string(),
                                    symbol: None,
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
    StopLockedOut,
    Redirect(String),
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
            send_host_msg(
                host_write,
                &PluginMessage::Notice {
                    level: NoticeLevel::Attention,
                    message: format_lockout_message(code, &detail),
                    symbol: None,
                },
            )
            .await?;
            Ok(None)
        }
        Err(ConnectError::Redirect { host }) => {
            reconnect_to_host(&host, cfg, state, host_write).await
        }
        Err(ConnectError::Transient(reason)) => {
            send_host_msg(
                host_write,
                &PluginMessage::Notice {
                    level: NoticeLevel::Working,
                    message: format!("Cedro connection pending: {reason}"),
                    symbol: None,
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
            send_host_msg(
                host_write,
                &PluginMessage::Notice {
                    level: NoticeLevel::Attention,
                    message: format_lockout_message(code, &detail),
                    symbol: None,
                },
            )
            .await?;
            Ok(None)
        }
        Err(ConnectError::Redirect { host }) => {
            warn!(host = %host, "Additional Cedro redirect exhausted hop limit");
            Ok(None)
        }
        Err(ConnectError::Transient(reason)) => {
            send_host_msg(
                host_write,
                &PluginMessage::Notice {
                    level: NoticeLevel::Working,
                    message: format!("Cedro redirect reconnect failed: {reason}"),
                    symbol: None,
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

async fn handle_host_message(
    msg: HostMessage,
    state: &mut BridgeState,
    cedro_conn: &mut Option<CedroConnection>,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    match msg {
        HostMessage::Ping { id } => {
            send_host_msg(host_write, &PluginMessage::Pong { id }).await?;
        }
        HostMessage::ListSymbols => {
            send_host_msg(
                host_write,
                &PluginMessage::SymbolsList {
                    symbols: state.default_symbols.clone(),
                },
            )
            .await?;
        }
        HostMessage::SubscribeTape { symbol } => {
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
        HostMessage::UnsubscribeTape { symbol } => {
            let sym = sanitize_symbol(&symbol);
            if state.tape_subs.remove(&sym) {
                state.tape_snapshot_done.remove(&sym);
                state.pending_tape_backfill.remove(&sym);
                if let Some(conn) = cedro_conn.as_mut() {
                    let _ = conn.send_raw(&cmd_unsubscribe_trades(&sym)).await;
                }
            }
        }
        HostMessage::SubscribeBook { symbol } => {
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
        HostMessage::UnsubscribeBook { symbol } => {
            let sym = sanitize_symbol(&symbol);
            if state.book_subs.remove(&sym) {
                state.books.remove(&sym);
                if let Some(conn) = cedro_conn.as_mut() {
                    let _ = conn.send_raw(&cmd_unsubscribe_book(&sym)).await;
                }
            }
        }
        HostMessage::FetchOhlcv {
            symbol,
            interval,
            request_id,
            limit,
            count,
        } => {
            let sym = sanitize_symbol(&symbol);
            let Some(period) = map_candle_period(&interval) else {
                send_host_msg(
                    host_write,
                    &PluginMessage::Notice {
                        level: NoticeLevel::Attention,
                        message: format!("Unsupported Cedro candle interval: {interval}"),
                        symbol: Some(sym),
                    },
                )
                .await?;
                return Ok(());
            };
            let cedro_req_id = state.next_cedro_req_id(request_id.as_deref());
            let host_req_id = request_id.unwrap_or_else(|| cedro_req_id.clone());
            let req_count = count.or(limit).unwrap_or(500);

            state.pending_candles.insert(
                cedro_req_id.clone(),
                PendingCandleRequest {
                    host_request_id: host_req_id,
                    interval,
                    candles: Vec::new(),
                },
            );

            if let Some(conn) = cedro_conn.as_mut() {
                let cmd = cmd_fetch_candles(&sym, &cedro_req_id, period, req_count);
                let _ = conn.send_raw(&cmd).await;
            }
        }
        HostMessage::LoadOlder { symbol, request_id } => {
            // `history_paging` capability is false; respond honestly with empty batch.
            send_host_msg(
                host_write,
                &PluginMessage::HistoryPrepended {
                    symbol: sanitize_symbol(&symbol),
                    request_id,
                    candles: Vec::new(),
                    has_more: false,
                },
            )
            .await?;
        }
        HostMessage::Shutdown => {}
    }
    Ok(())
}

async fn handle_cedro_message(
    msg: CedroMessage,
    state: &mut BridgeState,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<CedroLoopAction, String> {
    match msg {
        CedroMessage::Empty | CedroMessage::Connected => {}

        CedroMessage::ServerTime { raw } => {
            if let Some((date, _)) = parse_yyyymmddhhmmss_brt(&raw) {
                state.session_date = Some(date);
                debug!(session_date = %date.to_yyyymmdd(), "Updated session date from Cedro GTC");
            }
        }

        CedroMessage::Warning { severity, message } => {
            if matches!(severity, Some(8) | Some(10)) {
                warn!(severity = ?severity, msg = %message, "Cedro high-severity system warning");
                send_host_msg(
                    host_write,
                    &PluginMessage::Notice {
                        level: NoticeLevel::Attention,
                        message: format!(
                            "Cedro system warning (severity {}): {message}",
                            severity.unwrap_or(0)
                        ),
                        symbol: None,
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
                    &PluginMessage::Notice {
                        level: NoticeLevel::Working,
                        message:
                            "Cedro account permission is Delay (delayed market data, not real-time)"
                                .to_string(),
                        symbol: None,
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
            send_host_msg(
                host_write,
                &PluginMessage::Notice {
                    level: NoticeLevel::Attention,
                    message: format_lockout_message(code, &detail),
                    symbol: None,
                },
            )
            .await?;
            return Ok(CedroLoopAction::StopLockedOut);
        }

        CedroMessage::Error { code, detail } => {
            warn!(code = code, detail = %detail, "Cedro protocol error");
        }

        CedroMessage::TradeAdd(raw) => {
            let date = state.effective_session_date(&raw.symbol);
            let wire = raw_trade_to_wire(&raw, date);
            if state.tape_snapshot_done.contains(&raw.symbol) {
                send_host_msg(host_write, &PluginMessage::Trade(wire)).await?;
            } else {
                state
                    .pending_tape_backfill
                    .entry(raw.symbol)
                    .or_default()
                    .push(wire);
            }
        }

        CedroMessage::TradeSnapshotEnd { symbol } => {
            state.tape_snapshot_done.insert(symbol.clone());
            let trades = state
                .pending_tape_backfill
                .remove(&symbol)
                .unwrap_or_default();
            send_host_msg(host_write, &PluginMessage::TapeBackfill { symbol, trades }).await?;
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
            let book = state.books.entry(symbol.clone()).or_default();
            if let Some(output) = book.apply_add(&entry) {
                emit_book_output(symbol, output, host_write).await?;
            }
        }

        CedroMessage::BookUpdate(entry) => {
            let symbol = entry.symbol.clone();
            let book = state.books.entry(symbol.clone()).or_default();
            if let Some(output) = book.apply_update(&entry) {
                emit_book_output(symbol, output, host_write).await?;
            }
        }

        CedroMessage::BookDelete { symbol, kind } => {
            let book = state.books.entry(symbol.clone()).or_default();
            if let Some(output) = book.apply_delete(&kind) {
                emit_book_output(symbol, output, host_write).await?;
            }
        }

        CedroMessage::BookSnapshotEnd { symbol } => {
            let book = state.books.entry(symbol.clone()).or_default();
            let output = book.apply_snapshot_end();
            emit_book_output(symbol, output, host_write).await?;
        }

        CedroMessage::Candle(raw) => {
            if let Some(pending) = state.pending_candles.get_mut(&raw.request_id)
                && let Some(wire) = raw_candle_to_wire(&raw)
            {
                pending.candles.push(wire);
            }
        }

        CedroMessage::CandleEnd { symbol, request_id } => {
            let (host_request_id, interval, candles) =
                if let Some(pending) = state.pending_candles.remove(&request_id) {
                    (pending.host_request_id, pending.interval, pending.candles)
                } else {
                    (request_id, String::new(), Vec::new())
                };
            send_host_msg(
                host_write,
                &PluginMessage::OhlcvHistory {
                    symbol,
                    request_id: host_request_id,
                    interval,
                    candles,
                    is_last: true,
                },
            )
            .await?;
        }

        CedroMessage::Quote {
            symbol,
            time: _,
            fields,
        } => {
            let quote_state = state
                .quotes
                .entry(symbol.clone())
                .or_insert_with(|| SymbolQuoteState::new(symbol));
            quote_state.merge(&fields);
            if let Some(date) = quote_state.session_date() {
                state.session_date = Some(date);
            }
            let reference = quote_state.to_reference(state.global_data_mode);
            send_host_msg(host_write, &PluginMessage::QuoteReference(reference)).await?;
        }

        CedroMessage::Unknown(line) => {
            debug!(line = %line, "Unrecognized Cedro line ignored");
        }
    }

    Ok(CedroLoopAction::Continue)
}

async fn emit_book_output(
    symbol: String,
    output: BookOutput,
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
) -> Result<(), String> {
    let ts_ms = now_utc_ms();
    let msg = match output {
        BookOutput::Snapshot { bids, asks } => PluginMessage::BookSnapshot {
            symbol,
            ts_ms,
            bids,
            asks,
        },
        BookOutput::Delta { bids, asks } => PluginMessage::BookDelta {
            symbol,
            ts_ms,
            bids,
            asks,
        },
    };
    send_host_msg(host_write, &msg).await
}

fn raw_trade_to_wire(raw: &RawTrade, session_date: CivilDate) -> WireTrade {
    let ts_ms = brt_date_time_to_utc_ms(session_date, &raw.time).unwrap_or_else(now_utc_ms);
    WireTrade {
        symbol: raw.symbol.clone(),
        ts_ms,
        price: raw.price.normalize().to_string(),
        qty: raw.qty.normalize().to_string(),
        aggressor: raw.aggressor,
        trade_id: non_empty(&raw.trade_id),
        buy_broker: non_empty(&raw.buy_broker),
        sell_broker: non_empty(&raw.sell_broker),
    }
}

fn raw_candle_to_wire(raw: &RawCandle) -> Option<WireCandle> {
    let ts_ms = parse_candle_timestamp_brt(&raw.timestamp_brt)?;
    Some(WireCandle {
        ts_ms,
        open: raw.open.normalize().to_string(),
        high: raw.high.normalize().to_string(),
        low: raw.low.normalize().to_string(),
        close: raw.close.normalize().to_string(),
        volume: raw.volume_qty.normalize().to_string(),
        trades: Some(raw.trades),
        financial_volume: Some(raw.volume_fin.normalize().to_string()),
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

fn format_lockout_message(code: u32, detail: &str) -> String {
    let reason = match code {
        6 => "duplicate login on the same server",
        7 => "session permission lost or invalid login",
        8 => "duplicate login on another server",
        9 => "account access denied or permission revoked",
        _ => "authentication error",
    };
    if detail.is_empty() {
        format!(
            "Cedro E:{code} ({reason}). Auto-reconnect stopped immediately to protect your account from lockout."
        )
    } else {
        format!(
            "Cedro E:{code} ({reason}: {detail}). Auto-reconnect stopped immediately to protect your account from lockout."
        )
    }
}

async fn send_host_msg(
    host_write: &mut tokio::net::tcp::OwnedWriteHalf,
    msg: &PluginMessage,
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
    fn hello_message_matches_protocol_v1_contract() {
        let msg = PluginMessage::hello("deadbeef".to_string());
        let val = serde_json::to_value(&msg).unwrap();
        assert_eq!(val["type"], "hello");
        assert_eq!(val["schema"], 1);
        assert_eq!(val["plugin_id"], "cedro-crystal");
        assert_eq!(val["version"], "0.1.0");
        assert_eq!(val["token"], "deadbeef");
        assert_eq!(val["data_mode"], "unknown");
        assert_eq!(val["capabilities"]["book_capture"], true);
        assert_eq!(val["capabilities"]["history_paging"], false);
        assert_eq!(val["capabilities"]["traded_volume"], true);
        assert_eq!(val["capabilities"]["deal_counter"], false);
        assert_eq!(val["capabilities"]["ohlcv_history"], true);
        assert_eq!(val["capabilities"]["ohlcv_aggressor_split"], false);
        assert_eq!(val["capabilities"]["native_candle_intervals"], true);
        assert_eq!(val["capabilities"]["order_routing"], false);
    }
}
