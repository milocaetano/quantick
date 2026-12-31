//! quantick on one side, the venue on the other: one tape per symbol, one book
//! per symbol and one queue of candle requests per symbol, over one plugin
//! session. A symbol's ending (`.p`) names its market.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use quantick_plugin_protocol::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginDataMode, PluginSymbolInfoWire,
    PluginToHostMsg,
};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::OnceCell;
use tokio::sync::mpsc::{self, Sender, UnboundedSender};
use tracing::warn;

use crate::backfill::BinanceHttp;
use crate::backoff::{Backoff, DEFAULT_IDLE_TIMEOUT_SECS};
use crate::book_feed::{self, BookSource};
use crate::depth::BinanceDepthHttp;
use crate::history::{self, CandleRequest};
use crate::klines::BinanceKlineHttp;
use crate::outbound::{Outbound, Task};
use crate::reference::{self, wall_clock_ms};
use crate::stream::agg_trade_url;
use crate::tape::{self, Older, TapeSource};
use crate::{BinanceMarket, CAPABILITIES, PLUGIN_ID, PLUGIN_VERSION, symbols};
use quantick_plugin_kit::list;

const CHANNEL: usize = 1_024;

/// One market's origins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Venue {
    pub rest: String,
    pub trade_ws: String,
    pub depth_ws: String,
}

impl Venue {
    /// The venue's public origins for `market`.
    #[must_use]
    pub fn public(market: BinanceMarket) -> Self {
        Self {
            rest: market.rest_base().to_owned(),
            trade_ws: market.trade_ws_base().to_owned(),
            depth_ws: market.depth_ws_base().to_owned(),
        }
    }
}

/// Where to dial and what to say first.
#[derive(Debug, Clone)]
pub struct Options {
    pub host_addr: String,
    pub token: String,
    pub spot: Venue,
    pub futures: Venue,
    /// REST book levels per side.
    pub book_depth: u16,
}

impl Options {
    fn venue(&self, market: BinanceMarket) -> &Venue {
        match market {
            BinanceMarket::Spot => &self.spot,
            BinanceMarket::UsdM => &self.futures,
        }
    }
}

struct Tape {
    epoch: u64,
    older: UnboundedSender<Older>,
    _tasks: [Task; 3],
}

struct Book {
    epoch: u64,
    _task: Task,
}

struct Bridge {
    opts: Options,
    host: OwnedWriteHalf,
    frames: Sender<(u64, PluginToHostMsg)>,
    candle_frames: Sender<PluginToHostMsg>,
    candles: BTreeMap<String, (UnboundedSender<CandleRequest>, Task)>,
    tapes: BTreeMap<String, Tape>,
    books: BTreeMap<String, Book>,
    epochs: u64,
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

    fn outbound(&mut self) -> Outbound {
        self.epochs += 1;
        Outbound {
            epoch: self.epochs,
            frames: self.frames.clone(),
        }
    }

    fn start_tape(&mut self, symbol: &str, asked: usize) {
        let out = self.outbound();
        let epoch = out.epoch;
        let market = BinanceMarket::of(symbol);
        let venue = self.opts.venue(market).clone();
        let source = TapeSource {
            http: BinanceHttp::with_market_base(market, &venue.rest),
            url: agg_trade_url(&venue.trade_ws, &market.wire_symbol(symbol)),
            // Fixed seed keeps a single desktop client's retry reproducible.
            backoff: Backoff::for_feed(0x9E37_79B9_7F4A_7C15),
            idle_timeout: Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS),
        };
        let (older, requests) = mpsc::unbounded_channel();
        let tape = tape::run(
            symbol.to_owned(),
            asked,
            source,
            out.clone(),
            requests,
            older.clone(),
        );
        let tick = reference::price_tick(
            symbol.to_owned(),
            BinanceDepthHttp::with_market_base(market, &venue.rest),
            out.clone(),
        );
        let day = reference::day_opens(
            symbol.to_owned(),
            BinanceKlineHttp::with_market_base(market, &venue.rest),
            out,
        );
        let tasks = [
            Task(tokio::spawn(tape)),
            Task(tokio::spawn(tick)),
            Task(tokio::spawn(day)),
        ];
        let tape = Tape {
            epoch,
            older,
            _tasks: tasks,
        };
        self.tapes.insert(symbol.to_owned(), tape);
    }

    fn start_book(&mut self, symbol: &str) {
        let out = self.outbound();
        let epoch = out.epoch;
        let market = BinanceMarket::of(symbol);
        let venue = self.opts.venue(market);
        let source = BookSource {
            http: BinanceDepthHttp::with_market_base(market, &venue.rest),
            ws_base: venue.depth_ws.clone(),
            market,
            depth: self.opts.book_depth,
        };
        let task = Task(tokio::spawn(book_feed::run(symbol.to_owned(), source, out)));
        self.books
            .insert(symbol.to_owned(), Book { epoch, _task: task });
    }

    fn candle_request(&mut self, request: CandleRequest) {
        let market = BinanceMarket::of(&request.symbol);
        let rest = self.opts.venue(market).rest.clone();
        let out = self.candle_frames.clone();
        let (queue, _) = self
            .candles
            .entry(request.symbol.clone())
            .or_insert_with(|| {
                let (queue, requests) = mpsc::unbounded_channel();
                let source = BinanceKlineHttp::with_market_base(market, rest);
                let worker = history::serve(source, requests, out, wall_clock_ms);
                (queue, Task(tokio::spawn(worker)))
            });
        if queue.send(request).is_err() {
            warn!("the candle queue of a symbol is gone");
        }
    }

    /// Answer off the session loop: the first answer reads the venue's list.
    fn list_symbols(&self, request_id: u64, query: Option<String>) {
        let listing = Arc::clone(&self.listing);
        let (spot, futures) = (&self.opts.spot.rest, &self.opts.futures.rest);
        let (spot, futures) = (spot.clone(), futures.clone());
        let out = self.candle_frames.clone();
        tokio::spawn(async move {
            let read = listing.get_or_try_init(|| symbols::listing(&spot, &futures));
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
            HostToPluginMsg::SubscribeTape {
                symbol,
                backfill_count,
            } => self.start_tape(&symbol, backfill_count.unwrap_or(0)),
            HostToPluginMsg::UnsubscribeTape { symbol } => {
                self.tapes.remove(&symbol);
                // The host has forgotten the requests of this symbol.
                self.candles.remove(&symbol);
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
            } => self.candle_request(CandleRequest {
                request_id,
                symbol,
                interval_ms,
                span_ms,
                before_ms,
            }),
            HostToPluginMsg::LoadOlder {
                request_id,
                symbol,
                before_ms,
                count,
            } => {
                let older = Older {
                    request_id,
                    before_ms,
                    count,
                    attempt: 1,
                };
                let queued = self
                    .tapes
                    .get(&symbol)
                    .is_some_and(|tape| tape.older.send(older).is_ok());
                if !queued {
                    self.send(&PluginToHostMsg::HistoryPrepended {
                        request_id,
                        symbol,
                        trades: Vec::new(),
                        exhausted: false,
                        by_trade_id: false,
                    })
                    .await?;
                }
            }
            HostToPluginMsg::ListSymbols { request_id, query } => {
                self.list_symbols(request_id, query);
            }
            HostToPluginMsg::Shutdown => return Ok(false),
            _ => warn!("a message a market-data plugin does not take was ignored"),
        }
        Ok(true)
    }

    fn current(&self, epoch: u64) -> bool {
        self.tapes.values().any(|tape| tape.epoch == epoch)
            || self.books.values().any(|book| book.epoch == epoch)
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

    let (frames, mut venue) = mpsc::channel(CHANNEL);
    let (candle_frames, mut answers) = mpsc::channel(8);
    let mut bridge = Bridge {
        opts,
        host,
        frames,
        candle_frames,
        candles: BTreeMap::new(),
        tapes: BTreeMap::new(),
        books: BTreeMap::new(),
        epochs: 0,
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

    // Held across the loop: a read cancelled halfway must keep its bytes.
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
            Some((epoch, message)) = venue.recv() => {
                if bridge.current(epoch) {
                    bridge.send(&message).await?;
                }
            }
            Some(message) = answers.recv() => bridge.send(&message).await?,
        }
    }
}
