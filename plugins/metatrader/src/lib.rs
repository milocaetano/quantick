//! The MetaTrader 5 market-data plugin: the local tick bridge on one side,
//! quantick's provider protocol on the other.
//!
//! One listener per subscribed symbol waits for a bridge
//! (`bridge/quantick_bridge.py` or the Expert Advisor), and [`symbol::Symbol`]
//! turns what it reads into frames. It serves market data only: no order goes
//! anywhere from here. Only loopback is listened on.

mod settings;
mod symbol;
mod wire;

use std::collections::BTreeMap;
use std::time::Duration;

use quantick_feed_mt5::{Mt5Error, Mt5Event, ServerConfig, run_bridge_server};
use quantick_plugin_kit::candles::CandleRequest;
use quantick_plugin_kit::list;
use quantick_plugin_protocol::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode,
    PluginNoticeLevel, PluginToHostMsg,
};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::warn;

pub use settings::Settings;
use wire::PRINTS_PER_FRAME;

use symbol::Symbol;

/// The manifest's id.
pub const PLUGIN_ID: &str = "metatrader5";
/// The manifest's version.
pub const PLUGIN_VERSION: &str = "0.1.0";

/// Gap between attempts to listen on a port that refused to open.
const BIND_RETRY: Duration = Duration::from_secs(2);
const CHANNEL: usize = 4_096;
/// Events taken in one pass, so their prints travel in one frame.
const DRAIN: usize = 1_024;

/// Where to dial, what to say first and what the user set.
#[derive(Debug, Clone)]
pub struct Options {
    pub host_addr: String,
    pub token: String,
    pub settings: Settings,
}

/// What a symbol's listener task hands the session.
enum Heard {
    Event(Mt5Event),
    /// The listener could not be opened; said once per distinct reason.
    Closed(String),
}

struct Subscribed {
    symbol: Symbol,
    epoch: u64,
    listener: JoinHandle<()>,
}

impl Drop for Subscribed {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

/// Listen for `config`'s bridge until the task is aborted.
async fn listen(
    config: ServerConfig,
    name: String,
    epoch: u64,
    out: mpsc::Sender<(String, u64, Heard)>,
) {
    let mut said = String::new();
    loop {
        let (events_tx, mut events) = mpsc::channel(CHANNEL);
        let server = run_bridge_server(config.clone(), events_tx);
        tokio::pin!(server);
        let ended = loop {
            tokio::select! {
                // What the listener said goes before how it ended.
                biased;
                Some(event) = events.recv() => {
                    said.clear();
                    let heard = (name.clone(), epoch, Heard::Event(event));
                    if out.send(heard).await.is_err() {
                        return;
                    }
                }
                ended = &mut server => break ended,
            }
        };
        let Err(error) = ended else { return };
        let reason = error.to_string();
        if reason != said {
            said.clone_from(&reason);
            let heard = (name.clone(), epoch, Heard::Closed(reason));
            if out.send(heard).await.is_err() {
                return;
            }
        }
        if matches!(error, Mt5Error::NotThisMachine { .. }) {
            return;
        }
        tokio::time::sleep(BIND_RETRY).await;
    }
}

struct Bridge {
    settings: Settings,
    host: OwnedWriteHalf,
    events: mpsc::Sender<(String, u64, Heard)>,
    symbols: BTreeMap<String, Subscribed>,
    epochs: u64,
    book_generation: u64,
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

    async fn send_all(&mut self, messages: Vec<PluginToHostMsg>) -> Result<(), String> {
        for message in &messages {
            self.send(message).await?;
        }
        Ok(())
    }

    fn subscribe(&mut self, name: &str) -> &mut Symbol {
        let subscribed = self.symbols.entry(name.to_owned()).or_insert_with(|| {
            self.epochs += 1;
            let symbol = Symbol::new(name);
            let mut config = ServerConfig::new(name);
            config.listen_addr = self.settings.listen_addr_for(name);
            config.side_mode = self.settings.side_mode;
            config.book_capture = symbol.book_capture.clone();
            config.history_pager = symbol.pager.clone();
            let task = listen(config, name.to_owned(), self.epochs, self.events.clone());
            Subscribed {
                symbol,
                epoch: self.epochs,
                listener: tokio::spawn(task),
            }
        });
        &mut subscribed.symbol
    }

    /// `false` once quantick asked the plugin to end.
    async fn on_host(&mut self, message: HostToPluginMsg) -> Result<bool, String> {
        let replies = match message {
            HostToPluginMsg::Ping { seq } => vec![PluginToHostMsg::Pong { seq }],
            HostToPluginMsg::SubscribeTape { symbol, .. } => {
                self.subscribe(&symbol);
                Vec::new()
            }
            HostToPluginMsg::UnsubscribeTape { symbol } => {
                self.symbols.remove(&symbol);
                Vec::new()
            }
            HostToPluginMsg::SubscribeBook { symbol, .. } => {
                self.book_generation += 1;
                let generation = self.book_generation;
                self.subscribe(&symbol).book_capture.enable(generation);
                Vec::new()
            }
            HostToPluginMsg::UnsubscribeBook { symbol } => {
                if let Some(subscribed) = self.symbols.get(&symbol) {
                    subscribed.symbol.book_capture.disable();
                }
                Vec::new()
            }
            HostToPluginMsg::LoadOlder {
                request_id,
                symbol,
                before_ms,
                count,
            } => match self.symbols.get_mut(&symbol) {
                Some(subscribed) => subscribed.symbol.load_older(request_id, before_ms, count),
                None => Symbol::new(symbol).load_older(request_id, before_ms, count),
            },
            HostToPluginMsg::FetchOhlcv {
                request_id,
                symbol,
                interval_ms,
                span_ms,
                before_ms,
            } => {
                let request = CandleRequest {
                    request_id,
                    symbol: symbol.clone(),
                    interval_ms,
                    span_ms,
                    before_ms,
                };
                match self.symbols.get(&symbol) {
                    Some(subscribed) => subscribed.symbol.candles(request),
                    None => Symbol::new(symbol).candles(request),
                }
            }
            HostToPluginMsg::ListSymbols { request_id, query } => vec![list::answer(
                request_id,
                query.as_deref(),
                Err("the MetaTrader tick bridge has no symbol list"),
            )],
            HostToPluginMsg::Shutdown => return Ok(false),
            _ => {
                warn!("a message a market-data plugin does not take was ignored");
                Vec::new()
            }
        };
        self.send_all(replies).await?;
        Ok(true)
    }

    fn on_heard(&mut self, name: &str, epoch: u64, heard: Heard) -> Vec<PluginToHostMsg> {
        // Left over from a subscription that ended.
        let Some(subscribed) = self.symbols.get_mut(name).filter(|s| s.epoch == epoch) else {
            return Vec::new();
        };
        match heard {
            Heard::Event(event) => subscribed.symbol.on_event(event),
            Heard::Closed(reason) => vec![wire::notice(
                PluginNoticeLevel::Attention,
                Some(name),
                Some(reason),
                Some(
                    "Close what else listens on that port, or give this symbol a port of its \
                     own in the plugin's Ports setting."
                        .to_owned(),
                ),
            )],
        }
    }
}

/// Add `message`, joining prints to a batch of the same symbol just before it.
fn coalesce(out: &mut Vec<PluginToHostMsg>, message: PluginToHostMsg) {
    match (out.last_mut(), message) {
        (
            Some(PluginToHostMsg::TradesBatch { symbol, trades }),
            PluginToHostMsg::TradesBatch {
                symbol: next,
                trades: more,
            },
        ) if *symbol == next && trades.len() < PRINTS_PER_FRAME => trades.extend(more),
        (_, message) => out.push(message),
    }
}

/// Serve one quantick session until it says `shutdown` or goes away.
///
/// # Errors
///
/// Returns why quantick could not be reached or written to.
pub async fn run(options: Options) -> Result<(), String> {
    let stream = TcpStream::connect(&options.host_addr)
        .await
        .map_err(|e| format!("connect to quantick at {}: {e}", options.host_addr))?;
    let _ = stream.set_nodelay(true);
    let (read, host) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    let (events, mut heard) = mpsc::channel(CHANNEL);
    let mut bridge = Bridge {
        settings: options.settings,
        host,
        events,
        symbols: BTreeMap::new(),
        epochs: 0,
        book_generation: 0,
    };
    bridge
        .send(&PluginToHostMsg::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: PLUGIN_ID.to_owned(),
            version: PLUGIN_VERSION.to_owned(),
            secret: options.token,
            data_mode: PluginDataMode::Unknown,
            capabilities: PluginCapabilitiesWire {
                book_capture: true,
                traded_volume: true,
                ..PluginCapabilitiesWire::default()
            },
            execution: None,
        })
        .await?;
    for problem in bridge.settings.problems.clone() {
        let notice = wire::notice(PluginNoticeLevel::Attention, None, Some(problem), None);
        bridge.send(&notice).await?;
    }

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
            Some(first) = heard.recv() => {
                let mut out = Vec::new();
                let mut next = Some(first);
                let mut taken = 0;
                while let Some((name, epoch, event)) = next {
                    for message in bridge.on_heard(&name, epoch, event) {
                        coalesce(&mut out, message);
                    }
                    taken += 1;
                    next = (taken < DRAIN).then(|| heard.try_recv().ok()).flatten();
                }
                bridge.send_all(out).await?;
            }
        }
    }
}
