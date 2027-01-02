//! The MetaTrader 5 market-data plugin: the local tick bridge on one side,
//! quantick's provider protocol on the other.
//!
//! One listener per subscribed symbol waits for a bridge
//! (`bridge/quantick_bridge.py` or the Expert Advisor), started by [`supervise`]
//! when none dials in, and [`symbol::Symbol`] turns what it reads into frames.
//! [`query`] reads the symbol list and candles on demand. It serves market data
//! only: no order goes anywhere from here. Only loopback is listened on.
//! [`replay()`] is the other way this program runs: it downloads a day.

mod process;
mod query;
mod replay;
mod settings;
mod supervise;
mod symbol;
mod wire;

use std::collections::BTreeMap;
use std::time::Duration;

use quantick_feed_mt5::{Mt5Error, Mt5Event, ServerConfig, run_bridge_server};
use quantick_plugin_kit::candles::CandleRequest;
use quantick_plugin_kit::list;
use quantick_plugin_kit::session::{Host, Identity, Plugin, Task, serve};
use quantick_plugin_protocol::{HostToPluginMsg, PluginCapabilitiesWire, PluginToHostMsg};
use tokio::sync::{mpsc, watch};
use tracing::warn;

pub use replay::replay;
pub use settings::Settings;
use wire::PRINTS_PER_FRAME;

use query::Terminal;
use supervise::{Link, supervise};
use symbol::Symbol;

/// The manifest's id.
pub const PLUGIN_ID: &str = "metatrader5";
/// The manifest's version.
pub const PLUGIN_VERSION: &str = "0.1.0";

/// Gap between attempts to listen on a port that refused to open.
const BIND_RETRY: Duration = Duration::from_secs(2);
const CHANNEL: usize = 4_096;
/// Events held for one report, so their prints travel in one frame.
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
    /// Everything that waited together.
    Events(Vec<Mt5Event>),
    /// The listener could not be opened; said once per distinct reason.
    Closed(String),
}

struct Subscribed {
    symbol: Symbol,
    epoch: u64,
    _listener: Task,
    /// Keeps the symbol's tick bridge running; dropped with it.
    _bridge: Option<Task>,
}

/// Listen for `config`'s bridge until the task is aborted. Events wait here
/// while the session is busy, and the listener keeps reading meanwhile.
async fn listen(
    config: ServerConfig,
    name: String,
    epoch: u64,
    out: mpsc::Sender<(String, u64, Heard)>,
    link: watch::Sender<Link>,
) {
    let mut said = String::new();
    loop {
        let (events_tx, mut events) = mpsc::channel(CHANNEL);
        let server = run_bridge_server(config.clone(), events_tx);
        tokio::pin!(server);
        let mut waiting = Vec::new();
        let ended = loop {
            tokio::select! {
                // Take all that is ready before handing it over.
                biased;
                Some(event) = events.recv(), if waiting.len() < DRAIN => {
                    said.clear();
                    if let Mt5Event::Status(status) = &event {
                        link.send_modify(|link| link.hear(status));
                    }
                    waiting.push(event);
                }
                permit = out.reserve(), if !waiting.is_empty() => {
                    let Ok(permit) = permit else { return };
                    let heard = Heard::Events(std::mem::take(&mut waiting));
                    permit.send((name.clone(), epoch, heard));
                }
                ended = &mut server => break ended,
            }
        };
        // What the listener said goes before how it ended.
        while let Ok(event) = events.try_recv() {
            waiting.push(event);
        }
        if !waiting.is_empty() {
            let heard = (name.clone(), epoch, Heard::Events(waiting));
            if out.send(heard).await.is_err() {
                return;
            }
        }
        let Err(error) = ended else { return };
        link.send_modify(|link| link.bound = None);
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

/// Send `frames` from beside the session loop, in order.
fn answer(answers: &mpsc::Sender<PluginToHostMsg>, frames: Vec<PluginToHostMsg>) {
    let answers = answers.clone();
    tokio::spawn(async move {
        for frame in frames {
            if answers.send(frame).await.is_err() {
                return;
            }
        }
    });
}

struct Bridge {
    settings: Settings,
    events: mpsc::Sender<(String, u64, Heard)>,
    answers: mpsc::Sender<PluginToHostMsg>,
    symbols: BTreeMap<String, Subscribed>,
    terminal: Terminal,
    epochs: u64,
    book_generation: u64,
}

impl Bridge {
    fn subscribe(&mut self, name: &str) -> &mut Symbol {
        let subscribed = self.symbols.entry(name.to_owned()).or_insert_with(|| {
            self.epochs += 1;
            let symbol = Symbol::new(name);
            let mut config = ServerConfig::new(name);
            config.listen_addr = self.settings.listen_addr_for(name);
            config.side_mode = self.settings.side_mode;
            config.book_capture = symbol.book_capture.clone();
            config.history_pager = symbol.pager.clone();
            let (link, linked) = watch::channel(Link::default());
            let task = listen(
                config,
                name.to_owned(),
                self.epochs,
                self.events.clone(),
                link,
            );
            let bridge = self.settings.autostart.then(|| {
                let settings = self.settings.clone();
                let answers = self.answers.clone();
                let task = supervise(name.to_owned(), settings, linked, answers);
                Task(tokio::spawn(task))
            });
            Subscribed {
                symbol,
                epoch: self.epochs,
                _listener: Task(tokio::spawn(task)),
                _bridge: bridge,
            }
        });
        &mut subscribed.symbol
    }

    /// The frames one report puts on the wire.
    fn on_heard(&mut self, name: &str, epoch: u64, heard: Heard) -> Vec<PluginToHostMsg> {
        // Left over from a subscription that ended.
        let Some(subscribed) = self.symbols.get_mut(name).filter(|s| s.epoch == epoch) else {
            return Vec::new();
        };
        match heard {
            Heard::Events(events) => {
                let mut out = Vec::new();
                for event in events {
                    for message in subscribed.symbol.on_event(event) {
                        coalesce(&mut out, message);
                    }
                }
                out
            }
            Heard::Closed(reason) => vec![wire::attention(
                Some(name),
                reason,
                Some(
                    "Close what else listens on that port, or give this symbol a port of its \
                     own in the plugin's Ports setting.",
                ),
            )],
        }
    }
}

impl Plugin for Bridge {
    type Report = (String, u64, Heard);

    async fn on_host(&mut self, message: HostToPluginMsg, host: &mut Host) -> Result<(), String> {
        let replies = match message {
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
            HostToPluginMsg::ListSymbols { request_id, query } => {
                let (terminal, answers) = (self.terminal.clone(), self.answers.clone());
                tokio::spawn(async move {
                    let found = terminal.symbols().await;
                    let found = found.as_ref().map(|list| &**list);
                    let reply = list::answer(request_id, query.as_deref(), found);
                    // Nobody to tell once the session ended.
                    let _ = answers.send(reply).await;
                });
                Vec::new()
            }
            _ => {
                warn!("a message a market-data plugin does not take was ignored");
                Vec::new()
            }
        };
        for reply in &replies {
            host.send(reply).await?;
        }
        Ok(())
    }

    fn candles(&mut self, request: CandleRequest) -> Result<(), String> {
        let pushed = match self.symbols.get(&request.symbol) {
            Some(subscribed) => subscribed.symbol.candles(request.clone()),
            None => Symbol::new(request.symbol.clone()).candles(request.clone()),
        };
        let (terminal, answers) = (self.terminal.clone(), self.answers.clone());
        tokio::spawn(async move {
            let frames = terminal.candles(request, pushed).await;
            answer(&answers, frames);
        });
        Ok(())
    }

    async fn on_report(
        &mut self,
        (name, epoch, heard): Self::Report,
        host: &mut Host,
    ) -> Result<(), String> {
        for message in self.on_heard(&name, epoch, heard) {
            host.send(&message).await?;
        }
        Ok(())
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
    // One report at a time: the rest waits in the listeners, which batch it.
    let (events, reports) = mpsc::channel(1);
    let (answers_tx, answers) = mpsc::channel(CHANNEL);
    let problems = (options.settings.problems.iter())
        .map(|problem| wire::attention(None, problem.clone(), None))
        .collect();
    answer(&answers_tx, problems);
    let mut bridge = Bridge {
        terminal: Terminal::new(options.settings.clone()),
        settings: options.settings,
        events,
        answers: answers_tx,
        symbols: BTreeMap::new(),
        epochs: 0,
        book_generation: 0,
    };
    let identity = Identity {
        plugin_id: PLUGIN_ID,
        version: PLUGIN_VERSION,
        capabilities: PluginCapabilitiesWire {
            book_capture: true,
            traded_volume: true,
            ohlcv_history: true,
            ..PluginCapabilitiesWire::default()
        },
    };
    serve(
        &options.host_addr,
        options.token,
        identity,
        &mut bridge,
        reports,
        answers,
    )
    .await
}
