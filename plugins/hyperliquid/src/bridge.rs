//! quantick on one side, the venue on the other: one tape per symbol, one book
//! per symbol and one queue of candle requests, over one plugin session.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use quantick_plugin_protocol::{
    HostToPluginMsg, PluginBookCoverage, PluginNoticeLevel, PluginSymbolInfoWire, PluginToHostMsg,
};
use tokio::sync::OnceCell;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tracing::{info, warn};

use crate::backoff::{Backoff, DEFAULT_IDLE_TIMEOUT_SECS};
use crate::book::{BookFrame, HYPERLIQUID_LEVELS_PER_SIDE};
use crate::candles::{CANDLE_INTERVAL_1D, fetch_history};
use crate::depth::{BookSignal, run_depth_with_reconnect};
use crate::history::{self, CandleRequest};
use crate::stream::{TradeSignal, run_trades_with_reconnect};
use crate::wire::{MappedBatch, TradeMapper};
use crate::{CAPABILITIES, PLUGIN_ID, PLUGIN_VERSION, symbols};
use quantick_plugin_kit::day::{DAY_MS, keep_open};
use quantick_plugin_kit::list;
use quantick_plugin_kit::session::{
    self, Host, Identity, Plugin, Task, notice, quote, wall_clock_ms,
};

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

struct Bridge {
    opts: Options,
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
}

impl Plugin for Bridge {
    type Report = (String, u64, Venue);

    fn candles(&mut self, request: CandleRequest) -> Result<(), String> {
        self.candles
            .send(request)
            .map_err(|_| "the candle queue is gone".to_owned())
    }

    async fn on_host(&mut self, message: HostToPluginMsg, host: &mut Host) -> Result<(), String> {
        match message {
            HostToPluginMsg::SubscribeTape { symbol, .. } => self.start_tape(&symbol),
            HostToPluginMsg::UnsubscribeTape { symbol } => {
                self.tapes.remove(&symbol);
            }
            HostToPluginMsg::SubscribeBook { symbol, .. } => self.start_book(&symbol),
            HostToPluginMsg::UnsubscribeBook { symbol } => {
                self.books.remove(&symbol);
            }
            // The venue keeps no pageable trade history: an empty page, never
            // trades made up out of candles.
            HostToPluginMsg::LoadOlder {
                request_id, symbol, ..
            } => {
                host.send(&PluginToHostMsg::HistoryPrepended {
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
            _ => warn!("a message a market-data plugin does not take was ignored"),
        }
        Ok(())
    }

    async fn on_report(&mut self, report: Self::Report, host: &mut Host) -> Result<(), String> {
        let (symbol, epoch, event) = report;
        if let Venue::Book(signal) = event {
            if self.books.get(&symbol).is_some_and(|b| b.epoch == epoch) {
                host.send(&book_frame(symbol, signal)).await?;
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
                on_batch(host, symbol, batch, opening, connected).await?;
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
                host.send(&notice(level, &symbol, headline.map(str::to_owned)))
                    .await?;
            }
            Venue::RecoveryOver => {
                if std::mem::take(&mut tape.backfill_pending) {
                    let connected = tape.connected;
                    warn!(symbol, "no trades yet; the chart opens empty");
                    on_batch(host, symbol, MappedBatch::default(), true, connected).await?;
                }
            }
            Venue::DayOpen(day_start, open) => {
                host.send(&quote(&symbol, day_start, None, Some(open)))
                    .await?;
            }
            Venue::Book(_) => {}
        }
        Ok(())
    }
}

/// Put one venue batch on the tape, after the stretches where trades may be
/// missing around it: how many is unknown.
async fn on_batch(
    host: &mut Host,
    symbol: String,
    batch: MappedBatch,
    opening: bool,
    connected: bool,
) -> Result<(), String> {
    for gap in batch.losses {
        host.send(&PluginToHostMsg::TapeGap {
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
        return host.send(&message).await;
    }
    info!(
        symbol,
        count = batch.trades.len(),
        "venue recovery window ready"
    );
    host.send(&PluginToHostMsg::TapeBackfill {
        symbol: symbol.clone(),
        trades: batch.trades,
        complete: true,
    })
    .await?;
    // quantick keeps the word for a tab that joins later only once the
    // symbol has a tape, so it is said again behind the backfill.
    if connected {
        host.send(&notice(PluginNoticeLevel::Connected, &symbol, None))
            .await?;
    }
    Ok(())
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
    let (url, coin, events, symbol) = (&url, &coin, &events, &symbol);
    let read = |from_ms, to_ms| async move {
        let day = fetch_history(url, coin, CANDLE_INTERVAL_1D, DAY_MS, from_ms, to_ms).await;
        let bars = day.map(|day| day.bars).unwrap_or_default();
        bars.iter()
            .map(|bar| (bar.open_time_ms, bar.open))
            .collect()
    };
    keep_open(read, |day_start, open| async move {
        let report = (symbol.clone(), epoch, Venue::DayOpen(day_start, open));
        events.send(report).await.is_ok()
    })
    .await;
}

/// Serve one quantick session until it says `shutdown` or goes away. A venue
/// that does not answer never delays a `pong`: every connection is its own task.
///
/// # Errors
///
/// Returns why quantick could not be reached or written to.
pub async fn run(opts: Options) -> Result<(), String> {
    let (host_addr, token) = (opts.host_addr.clone(), opts.token.clone());
    let (events, venue) = mpsc::channel(CHANNEL);
    let (candles, requests) = mpsc::unbounded_channel();
    let (frames, answers) = mpsc::channel(8);
    let _history = Task(tokio::spawn(history::serve(
        opts.venue_url.clone(),
        requests,
        frames.clone(),
        wall_clock_ms,
    )));
    let mut bridge = Bridge {
        opts,
        events,
        candles,
        tapes: BTreeMap::new(),
        books: BTreeMap::new(),
        epochs: 0,
        frames,
        listing: Arc::default(),
    };
    let identity = Identity {
        plugin_id: PLUGIN_ID,
        version: PLUGIN_VERSION,
        capabilities: CAPABILITIES,
    };
    session::serve(&host_addr, token, identity, &mut bridge, venue, answers).await
}
