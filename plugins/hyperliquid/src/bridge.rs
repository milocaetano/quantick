//! quantick on one side, the venue on the other: one tape per symbol, one book
//! per symbol and one queue of candle requests, over one plugin session.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use quantick_plugin_protocol::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginBookCoverage, PluginDataMode,
    PluginNoticeLevel, PluginSymbolInfoWire, PluginToHostMsg,
};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::OnceCell;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use crate::backoff::{Backoff, DEFAULT_IDLE_TIMEOUT_SECS};
use crate::book::{BookFrame, HYPERLIQUID_LEVELS_PER_SIDE};
use crate::candles::{CANDLE_INTERVAL_1D, DAY_MS, fetch_history};
use crate::day::{after_read, utc_day_start};
use crate::depth::{BookSignal, run_depth_with_reconnect};
use crate::history::{self, CandleRequest};
use crate::stream::{TradeSignal, run_trades_with_reconnect};
use crate::wire::{MappedBatch, TradeMapper};
use crate::{CAPABILITIES, PLUGIN_ID, PLUGIN_VERSION, symbols};
use quantick_plugin_kit::list;

/// How long a new tape waits for the venue's first trades before it opens
/// empty, so the chart stops loading.
pub const STARTUP_RECOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const TRADE_RECONNECT_SEED: u64 = 0x4859_5045_525F_5452;
const DEPTH_RECONNECT_SEED: u64 = 0x4859_5045_525F_4C32;
const CHANNEL: usize = 1_024;

/// Where to dial and what to say first.
#[derive(Debug, Clone)]
pub struct Options {
    pub host_addr: String,
    pub token: String,
    pub venue_url: String,
    pub recovery_timeout: Duration,
}

/// What a venue task reports.
enum Venue {
    Trades(TradeSignal),
    RecoveryOver,
    DayOpen(i64, quantick_plugin_protocol::Decimal),
    Book(BookSignal),
}

/// A spawned task, aborted when dropped.
struct Task(JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Tape {
    /// Which spawn of the symbol's tasks this is: an earlier one's late events
    /// are not heard.
    epoch: u64,
    /// The first batch is the venue's recovery window and opens the chart.
    backfill_pending: bool,
    connected: bool,
    ever_connected: bool,
    _tasks: Vec<Task>,
}

struct Book {
    epoch: u64,
    _tasks: [Task; 2],
}

type Events = Sender<(String, u64, Venue)>;

/// Pass one task's reports on, stamped with its symbol and epoch.
fn forward<T: Send + 'static>(
    mut from: Receiver<T>,
    events: Events,
    symbol: String,
    epoch: u64,
    wrap: fn(T) -> Venue,
) -> Task {
    Task(tokio::spawn(async move {
        while let Some(report) = from.recv().await {
            if events
                .send((symbol.clone(), epoch, wrap(report)))
                .await
                .is_err()
            {
                return;
            }
        }
    }))
}

fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

struct Bridge {
    opts: Options,
    host: OwnedWriteHalf,
    events: Events,
    candles: mpsc::UnboundedSender<CandleRequest>,
    tapes: BTreeMap<String, Tape>,
    books: BTreeMap<String, Book>,
    epochs: u64,
    /// Where an answer that was fetched off the session loop goes.
    frames: Sender<PluginToHostMsg>,
    /// The venue's list, kept for the session once it was read.
    listing: Arc<OnceCell<Vec<PluginSymbolInfoWire>>>,
}

impl Bridge {
    async fn send(&mut self, message: &PluginToHostMsg) -> Result<(), String> {
        let mut line = serde_json::to_string(message).map_err(|e| format!("encode: {e}"))?;
        line.push('\n');
        self.host
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write to quantick: {e}"))
    }

    async fn notice(
        &mut self,
        level: PluginNoticeLevel,
        symbol: &str,
        headline: Option<&str>,
    ) -> Result<(), String> {
        self.send(&PluginToHostMsg::Notice {
            level,
            symbol: Some(symbol.to_owned()),
            headline: headline.map(str::to_owned),
            next_step: None,
            unlisted: None,
        })
        .await
    }

    fn start_tape(&mut self, symbol: &str) {
        self.epochs += 1;
        let epoch = self.epochs;
        let (url, coin) = (self.opts.venue_url.clone(), crate::coin(symbol));

        let (trades, signals) = mpsc::channel(CHANNEL);
        let (stream_url, stream_coin) = (url.clone(), coin.clone());
        let stream = tokio::spawn(async move {
            run_trades_with_reconnect(
                &stream_url,
                &stream_coin,
                &trades,
                TradeMapper::new(&stream_coin),
                Backoff::for_feed(TRADE_RECONNECT_SEED),
                Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS),
            )
            .await;
        });

        let events = self.events.clone();
        let (day_symbol, wait) = (symbol.to_owned(), self.opts.recovery_timeout);
        let recovery = tokio::spawn({
            let (events, symbol) = (events.clone(), day_symbol.clone());
            async move {
                tokio::time::sleep(wait).await;
                let _ = events.send((symbol, epoch, Venue::RecoveryOver)).await;
            }
        });
        let day = tokio::spawn(read_day_opens(url, coin, events.clone(), day_symbol, epoch));

        let tape = Tape {
            epoch,
            backfill_pending: true,
            connected: false,
            ever_connected: false,
            _tasks: vec![
                Task(stream),
                Task(recovery),
                Task(day),
                forward(signals, events, symbol.to_owned(), epoch, Venue::Trades),
            ],
        };
        self.tapes.insert(symbol.to_owned(), tape);
    }

    fn start_book(&mut self, symbol: &str) {
        self.epochs += 1;
        let epoch = self.epochs;
        let (url, coin) = (self.opts.venue_url.clone(), crate::coin(symbol));
        let (signals, from) = mpsc::channel(CHANNEL);
        let capture = tokio::spawn(async move {
            let backoff = Backoff::for_feed(DEPTH_RECONNECT_SEED ^ epoch);
            run_depth_with_reconnect(&url, &coin, &signals, backoff).await;
        });
        let forwarded = forward(
            from,
            self.events.clone(),
            symbol.to_owned(),
            epoch,
            Venue::Book,
        );
        let book = Book {
            epoch,
            _tasks: [Task(capture), forwarded],
        };
        self.books.insert(symbol.to_owned(), book);
    }

    /// Answer off the session loop: the first answer reads the venue's list.
    fn list_symbols(&self, request_id: u64, query: Option<String>) {
        let listing = Arc::clone(&self.listing);
        let url = self.opts.venue_url.clone();
        let out = self.frames.clone();
        tokio::spawn(async move {
            let read = listing.get_or_try_init(|| symbols::listing(&url));
            let message = list::answer(request_id, query.as_deref(), read.await);
            if out.send(message).await.is_err() {
                warn!("the session ended before the symbols were listed");
            }
        });
    }

    /// `false` once quantick asked the plugin to end.
    async fn on_host(&mut self, message: HostToPluginMsg) -> Result<bool, String> {
        match message {
            HostToPluginMsg::Ping { seq } => self.send(&PluginToHostMsg::Pong { seq }).await?,
            HostToPluginMsg::SubscribeTape { symbol, .. } => self.start_tape(&symbol),
            HostToPluginMsg::UnsubscribeTape { symbol } => {
                self.tapes.remove(&symbol);
            }
            HostToPluginMsg::SubscribeBook { symbol, .. } => self.start_book(&symbol),
            HostToPluginMsg::UnsubscribeBook { symbol } => {
                self.books.remove(&symbol);
            }
            HostToPluginMsg::FetchOhlcv {
                request_id,
                symbol,
                interval_ms,
                span_ms,
                before_ms,
            } => {
                let request = CandleRequest {
                    request_id,
                    symbol,
                    interval_ms,
                    span_ms,
                    before_ms,
                };
                self.candles
                    .send(request)
                    .map_err(|_| "the candle queue is gone".to_owned())?;
            }
            // The venue keeps no pageable trade history: an empty page, never
            // trades made up out of candles.
            HostToPluginMsg::LoadOlder {
                request_id, symbol, ..
            } => {
                self.send(&PluginToHostMsg::HistoryPrepended {
                    request_id,
                    symbol,
                    trades: Vec::new(),
                    exhausted: true,
                    by_trade_id: false,
                })
                .await?;
            }
            HostToPluginMsg::ListSymbols { request_id, query } => {
                self.list_symbols(request_id, query);
            }
            HostToPluginMsg::Shutdown => return Ok(false),
            _ => warn!("a message a market-data plugin does not take was ignored"),
        }
        Ok(true)
    }

    async fn on_venue(&mut self, symbol: String, epoch: u64, event: Venue) -> Result<(), String> {
        if let Venue::Book(signal) = event {
            if self.books.get(&symbol).is_some_and(|b| b.epoch == epoch) {
                self.send(&book_frame(symbol, signal)).await?;
            }
            return Ok(());
        }
        let Some(tape) = self.tapes.get_mut(&symbol).filter(|t| t.epoch == epoch) else {
            return Ok(());
        };
        match event {
            Venue::Trades(TradeSignal::Batch(batch)) => {
                let opening = std::mem::take(&mut tape.backfill_pending);
                let connected = tape.connected;
                self.on_batch(symbol, batch, opening, connected).await?;
            }
            Venue::Trades(TradeSignal::Link(up)) => {
                tape.connected = up;
                tape.ever_connected |= up;
                let (level, headline) = match (up, tape.ever_connected) {
                    (true, _) => (PluginNoticeLevel::Connected, None),
                    (false, true) => (
                        PluginNoticeLevel::Reconnecting,
                        Some("Hyperliquid disconnected — reconnecting"),
                    ),
                    (false, false) => (
                        PluginNoticeLevel::Working,
                        Some("connecting to Hyperliquid"),
                    ),
                };
                self.notice(level, &symbol, headline).await?;
            }
            Venue::RecoveryOver => {
                if std::mem::take(&mut tape.backfill_pending) {
                    let connected = tape.connected;
                    warn!(symbol, "no trades yet; the chart opens empty");
                    self.on_batch(symbol, MappedBatch::default(), true, connected)
                        .await?;
                }
            }
            Venue::DayOpen(day_start, open) => {
                self.send(&PluginToHostMsg::QuoteReference {
                    symbol,
                    timestamp_ms: day_start,
                    prev_close: None,
                    open: None,
                    high: None,
                    low: None,
                    last: None,
                    tick_size: None,
                    data_mode: PluginDataMode::Unknown,
                    day_open: Some(open),
                })
                .await?;
            }
            Venue::Book(_) => {}
        }
        Ok(())
    }

    /// Put one venue batch on the tape, after the stretches where trades may be
    /// missing around it: how many is unknown.
    async fn on_batch(
        &mut self,
        symbol: String,
        batch: MappedBatch,
        opening: bool,
        connected: bool,
    ) -> Result<(), String> {
        for gap in batch.losses {
            self.send(&PluginToHostMsg::TapeGap {
                symbol: symbol.clone(),
                from_ms: gap.from_ms,
                to_ms: gap.to_ms,
                missing_messages: None,
                non_monotonic: false,
            })
            .await?;
        }
        if !opening {
            let trades = batch.trades;
            let message = if batch.recovery {
                PluginToHostMsg::RecoveredTrades { symbol, trades }
            } else {
                PluginToHostMsg::TradesBatch { symbol, trades }
            };
            return self.send(&message).await;
        }
        info!(
            symbol,
            count = batch.trades.len(),
            "venue recovery window ready"
        );
        self.send(&PluginToHostMsg::TapeBackfill {
            symbol: symbol.clone(),
            trades: batch.trades,
            complete: true,
        })
        .await?;
        // quantick keeps the word for a tab that joins later only once the
        // symbol has a tape, so it is said again behind the backfill.
        if connected {
            self.notice(PluginNoticeLevel::Connected, &symbol, None)
                .await?;
        }
        Ok(())
    }
}

fn book_frame(symbol: String, signal: BookSignal) -> PluginToHostMsg {
    match signal {
        BookSignal::Frame(BookFrame::Snapshot {
            time_ms,
            bids,
            asks,
        }) => PluginToHostMsg::BookSnapshot {
            symbol,
            timestamp_ms: time_ms,
            sequence: None,
            bids,
            asks,
            coverage: Some(PluginBookCoverage::Window(
                HYPERLIQUID_LEVELS_PER_SIDE as u32,
            )),
        },
        BookSignal::Frame(BookFrame::Delta {
            time_ms,
            bids,
            asks,
        }) => PluginToHostMsg::BookDelta {
            symbol,
            timestamp_ms: time_ms,
            sequence: None,
            bids,
            asks,
        },
        BookSignal::Down => PluginToHostMsg::BookDown {
            symbol,
            resyncing: false,
        },
    }
}

/// Keep the tape's day open current until the tape is dropped.
async fn read_day_opens(url: String, coin: String, events: Events, symbol: String, epoch: u64) {
    loop {
        let asked = wall_clock_ms();
        let day = fetch_history(
            &url,
            &coin,
            CANDLE_INTERVAL_1D,
            DAY_MS,
            utc_day_start(asked),
            asked,
        )
        .await;
        let candles = day.map(|day| day.bars).unwrap_or_default();
        let (open, wait) = after_read(&candles, asked, wall_clock_ms());
        if let Some((day_start, open)) = open {
            let report = (symbol.clone(), epoch, Venue::DayOpen(day_start, open));
            if events.send(report).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(wait).await;
    }
}

/// Serve one quantick session until it says `shutdown` or goes away. A venue
/// that does not answer never delays a `pong`: every connection is its own task.
///
/// # Errors
///
/// Returns why quantick could not be reached or written to.
pub async fn run(opts: Options) -> Result<(), String> {
    let stream = TcpStream::connect(&opts.host_addr)
        .await
        .map_err(|e| format!("connect to quantick at {}: {e}", opts.host_addr))?;
    let _ = stream.set_nodelay(true);
    let (read, host) = stream.into_split();
    let mut lines = BufReader::new(read).lines();

    let (events, mut venue) = mpsc::channel(CHANNEL);
    let (candles, requests) = mpsc::unbounded_channel();
    let (frames, mut answers) = mpsc::channel(8);
    let _history = Task(tokio::spawn(history::serve(
        opts.venue_url.clone(),
        requests,
        frames.clone(),
        wall_clock_ms,
    )));
    let mut bridge = Bridge {
        opts,
        host,
        events,
        candles,
        tapes: BTreeMap::new(),
        books: BTreeMap::new(),
        epochs: 0,
        frames,
        listing: Arc::default(),
    };
    bridge
        .send(&PluginToHostMsg::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: PLUGIN_ID.to_owned(),
            version: PLUGIN_VERSION.to_owned(),
            secret: bridge.opts.token.clone(),
            data_mode: PluginDataMode::Unknown,
            capabilities: CAPABILITIES,
            execution: None,
        })
        .await?;

    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Some(line) = line.map_err(|e| format!("read from quantick: {e}"))? else {
                    return Ok(());
                };
                if line.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<HostToPluginMsg>(&line) {
                    Ok(message) => {
                        if !bridge.on_host(message).await? {
                            return Ok(());
                        }
                    }
                    Err(error) => warn!(%error, "ignored a line from quantick"),
                }
            }
            Some((symbol, epoch, event)) = venue.recv() => {
                bridge.on_venue(symbol, epoch, event).await?;
            }
            Some(frame) = answers.recv() => bridge.send(&frame).await?,
        }
    }
}
