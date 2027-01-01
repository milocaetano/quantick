//! quantick on one side, the venue on the other: one tape per symbol, one book
//! per symbol and one queue of candle requests per symbol, over one plugin
//! session. A symbol's ending (`.p`) names its market.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use quantick_plugin_protocol::{HostToPluginMsg, PluginSymbolInfoWire, PluginToHostMsg};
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
use crate::reference;
use crate::stream::agg_trade_url;
use crate::tape::{self, Older, TapeSource};
use crate::{BinanceMarket, CAPABILITIES, PLUGIN_ID, PLUGIN_VERSION, symbols};
use quantick_plugin_kit::list;
use quantick_plugin_kit::session::{self, Host, Identity, Plugin, wall_clock_ms};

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

    fn current(&self, epoch: u64) -> bool {
        self.tapes.values().any(|tape| tape.epoch == epoch)
            || self.books.values().any(|book| book.epoch == epoch)
    }
}

impl Plugin for Bridge {
    type Report = (u64, PluginToHostMsg);

    fn candles(&mut self, request: CandleRequest) -> Result<(), String> {
        self.candle_request(request);
        Ok(())
    }

    async fn on_report(&mut self, report: Self::Report, host: &mut Host) -> Result<(), String> {
        let (epoch, message) = report;
        if self.current(epoch) {
            host.send(&message).await?;
        }
        Ok(())
    }

    async fn on_host(&mut self, message: HostToPluginMsg, host: &mut Host) -> Result<(), String> {
        match message {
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
                    host.send(&PluginToHostMsg::HistoryPrepended {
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
            _ => warn!("a message a market-data plugin does not take was ignored"),
        }
        Ok(())
    }
}

/// Serve one quantick session until it says `shutdown` or goes away. A venue
/// that does not answer never delays a `pong`: every connection is its own task.
///
/// # Errors
///
/// Returns why quantick could not be reached or written to.
pub async fn run(opts: Options) -> Result<(), String> {
    let (host_addr, token) = (opts.host_addr.clone(), opts.token.clone());
    let (frames, venue) = mpsc::channel(CHANNEL);
    let (candle_frames, answers) = mpsc::channel(8);
    let mut bridge = Bridge {
        opts,
        frames,
        candle_frames,
        candles: BTreeMap::new(),
        tapes: BTreeMap::new(),
        books: BTreeMap::new(),
        epochs: 0,
        listing: Arc::default(),
    };
    let identity = Identity {
        plugin_id: PLUGIN_ID,
        version: PLUGIN_VERSION,
        capabilities: CAPABILITIES,
    };
    session::serve(&host_addr, token, identity, &mut bridge, venue, answers).await
}
