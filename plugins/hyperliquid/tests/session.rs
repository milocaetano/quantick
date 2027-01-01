//! The plugin between a scripted venue and a scripted quantick, both on
//! loopback. `golden/<case>.venue.json` is what the venue says, one list per
//! connection; `golden/<case>.plugin.ndjson` is what the plugin then says, the
//! same lines quantick's own side of the comparison reads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_plugin_hyperliquid::{CAPABILITIES, Options, PLUGIN_ID, run};
use quantick_plugin_protocol::{HostToPluginMsg, PluginManifest, PluginToHostMsg};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

const PATIENCE: Duration = Duration::from_secs(10);

/// What the venue answers, and what it saw.
#[derive(Default)]
struct Script {
    trades: Vec<Vec<Value>>,
    book: Vec<Vec<Value>>,
    /// Rows of the one-minute candles; the daily request answers `day_open`.
    candles: Vec<Value>,
    day_open: Option<&'static str>,
    /// How long the venue keeps the trades back once subscribed.
    trades_after: Duration,
}

/// A venue on loopback. Every connection but the last scripted one of its kind
/// closes after its frames. The receiver hears each connection end.
async fn venue(script: Script) -> (String, UnboundedReceiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (closed, heard) = unbounded_channel();
    let script = Arc::new(script);
    let used = Arc::new(Mutex::new((0_usize, 0_usize)));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (script, used, closed) = (script.clone(), used.clone(), closed.clone());
            tokio::spawn(async move {
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                while let Some(Ok(message)) = socket.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let asked: Value = serde_json::from_str(&text).unwrap();
                    if asked["method"] == "post" {
                        let rows = candle_rows(&script, &asked);
                        let reply = json!({"channel": "post", "data": {"id": asked["id"],
                            "response": {"type": "info", "payload": {"data": rows}}}});
                        let _ = socket.send(Message::Text(reply.to_string())).await;
                        continue;
                    }
                    let kind = match asked["subscription"]["type"].as_str() {
                        Some("trades") => "trades",
                        Some("l2Book") => "book",
                        _ => continue,
                    };
                    let (frames, last) = {
                        let mut used = used.lock().unwrap();
                        let (lists, next) = if kind == "trades" {
                            (&script.trades, &mut used.0)
                        } else {
                            (&script.book, &mut used.1)
                        };
                        let frames = lists.get(*next).cloned().unwrap_or_default();
                        *next += 1;
                        (frames, *next >= lists.len())
                    };
                    if kind == "trades" {
                        tokio::time::sleep(script.trades_after).await;
                    }
                    for frame in frames {
                        let _ = socket.send(Message::Text(frame.to_string())).await;
                    }
                    if !last {
                        let _ = socket.close(None).await;
                    }
                }
                let _ = closed.send(());
            });
        }
    });
    (url, heard)
}

fn candle_rows(script: &Script, asked: &Value) -> Vec<Value> {
    let request = &asked["request"]["payload"]["req"];
    if request["interval"] != "1d" {
        return script.candles.clone();
    }
    let Some(open) = script.day_open else {
        return Vec::new();
    };
    let start = request["startTime"].as_i64().unwrap();
    vec![
        json!({"t": start, "T": start + 86_399_999, "o": open, "h": open, "l": open,
        "c": open, "v": "1", "n": 1}),
    ]
}

struct Host {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Host {
    /// Start the plugin against `venue_url` and take its `hello`.
    async fn start(venue_url: String, recovery_timeout: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let options = Options {
            host_addr: listener.local_addr().unwrap().to_string(),
            token: "secret".to_owned(),
            venue_url,
            recovery_timeout,
        };
        tokio::spawn(run(options));
        let (stream, _): (TcpStream, _) = listener.accept().await.unwrap();
        let (read, writer) = stream.into_split();
        let mut host = Self {
            lines: BufReader::new(read).lines(),
            writer,
        };
        let PluginToHostMsg::Hello {
            plugin_id,
            secret,
            capabilities,
            ..
        } = host.next().await
        else {
            panic!("hello comes first");
        };
        assert_eq!((plugin_id.as_str(), secret.as_str()), (PLUGIN_ID, "secret"));
        assert_eq!(capabilities, CAPABILITIES);
        host
    }

    async fn say(&mut self, message: HostToPluginMsg) {
        let mut line = serde_json::to_string(&message).unwrap();
        line.push('\n');
        self.writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn next(&mut self) -> PluginToHostMsg {
        let line = tokio::time::timeout(PATIENCE, self.lines.next_line())
            .await
            .expect("the plugin went quiet")
            .unwrap()
            .expect("the plugin closed");
        serde_json::from_str(&line).unwrap()
    }

    async fn tape(&mut self) {
        self.say(HostToPluginMsg::SubscribeTape {
            symbol: "BTC".to_owned(),
            backfill_count: Some(1_000),
        })
        .await;
    }

    async fn book(&mut self) {
        self.say(HostToPluginMsg::SubscribeBook {
            symbol: "BTC".to_owned(),
            depth: None,
        })
        .await;
    }

    /// Nothing but the `pong` is waiting.
    async fn assert_quiet(&mut self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.say(HostToPluginMsg::Ping { seq: 9 }).await;
        assert_eq!(self.next().await, PluginToHostMsg::Pong { seq: 9 });
    }
}

fn golden(name: &str) -> (Value, Vec<PluginToHostMsg>) {
    let read = |file: String| {
        let path = format!("{}/tests/golden/{file}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let venue = serde_json::from_str(&read(format!("{name}.venue.json"))).unwrap();
    let frames = read(format!("{name}.plugin.ndjson"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (venue, frames)
}

fn connections(value: &Value) -> Vec<Vec<Value>> {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

async fn heard(host: &mut Host, expected: &[PluginToHostMsg], case: &str) {
    for (at, expected) in expected.iter().enumerate() {
        assert_eq!(&host.next().await, expected, "{case}: frame {at}");
    }
}

#[tokio::test]
async fn a_tape_is_what_the_recording_says_through_every_reconnect() {
    for case in ["start", "reconnect"] {
        let (script, expected) = golden(case);
        let (url, _closed) = venue(Script {
            trades: connections(&script["trades"]),
            ..Script::default()
        })
        .await;
        let mut host = Host::start(url, PATIENCE).await;
        host.tape().await;
        heard(&mut host, &expected, case).await;
        host.assert_quiet().await;
    }
}

#[tokio::test]
async fn the_book_is_a_snapshot_then_changes_and_goes_down_with_its_connection() {
    let (script, expected) = golden("book");
    let (url, _closed) = venue(Script {
        book: connections(&script["book"]),
        ..Script::default()
    })
    .await;
    let mut host = Host::start(url, PATIENCE).await;
    host.book().await;
    heard(&mut host, &expected, "book").await;
    host.assert_quiet().await;
}

fn candles(request_id: u64, interval_ms: i64) -> HostToPluginMsg {
    HostToPluginMsg::FetchOhlcv {
        request_id,
        symbol: "BTC".to_owned(),
        interval_ms,
        span_ms: 120_000,
        before_ms: Some(1_681_923_719_999),
    }
}

#[tokio::test]
async fn candle_requests_are_each_answered_in_turn() {
    let (script, expected) = golden("candles");
    let (url, _closed) = venue(Script {
        candles: script["candles"].as_array().unwrap().clone(),
        ..Script::default()
    })
    .await;
    let mut host = Host::start(url, PATIENCE).await;
    host.say(candles(1, 60_000)).await;
    host.say(candles(2, 90_000)).await;
    heard(&mut host, &expected, "candles").await;
    let unsupported = PluginToHostMsg::OhlcvHistory {
        request_id: 2,
        symbol: "BTC".to_owned(),
        interval_ms: 90_000,
        candles: Vec::new(),
        is_last: true,
        incomplete: true,
    };
    assert_eq!(host.next().await, unsupported);
}

#[tokio::test]
async fn a_tape_reads_the_days_open_off_the_venue() {
    let (url, _closed) = venue(Script {
        day_open: Some("76490.01"),
        ..Script::default()
    })
    .await;
    let mut host = Host::start(url, PATIENCE).await;
    host.tape().await;
    let PluginToHostMsg::QuoteReference {
        timestamp_ms,
        day_open,
        last,
        tick_size,
        ..
    } = host.next().await
    else {
        panic!("expected the day's open");
    };
    assert_eq!(timestamp_ms % 86_400_000, 0, "the day it belongs to");
    assert_eq!(day_open, "76490.01".parse().ok());
    assert_eq!(
        (last, tick_size),
        (None, None),
        "nothing the venue did not say"
    );
}

/// A venue that takes the connection and never answers: `ping` is answered,
/// an older page is empty, and the tape opens empty once the wait is over.
#[tokio::test]
async fn a_silent_venue_never_holds_back_quantick() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", silent.local_addr().unwrap());
    let mut host = Host::start(url, Duration::from_millis(500)).await;
    host.tape().await;
    host.say(HostToPluginMsg::Ping { seq: 1 }).await;
    assert_eq!(host.next().await, PluginToHostMsg::Pong { seq: 1 });
    host.say(HostToPluginMsg::LoadOlder {
        request_id: 4,
        symbol: "BTC".to_owned(),
        before_ms: 1,
        count: 100,
    })
    .await;
    assert_eq!(
        host.next().await,
        PluginToHostMsg::HistoryPrepended {
            request_id: 4,
            symbol: "BTC".to_owned(),
            trades: Vec::new(),
            exhausted: true,
            by_trade_id: false,
        }
    );
    assert_eq!(
        host.next().await,
        PluginToHostMsg::TapeBackfill {
            symbol: "BTC".to_owned(),
            trades: Vec::new(),
            complete: true,
        }
    );
}

/// The first batch opens the chart only inside the wait: past it the chart has
/// opened empty, and the batch is still the venue's recovery window.
#[tokio::test]
async fn a_batch_after_the_recovery_wait_is_recovered() {
    let (script, _) = golden("start");
    let (url, _closed) = venue(Script {
        trades: connections(&script["trades"]),
        trades_after: Duration::from_millis(900),
        ..Script::default()
    })
    .await;
    let mut host = Host::start(url, Duration::from_millis(200)).await;
    host.tape().await;
    let mut opening = None;
    let recovered = loop {
        match host.next().await {
            PluginToHostMsg::TapeBackfill { trades, .. } => opening = Some(trades.len()),
            PluginToHostMsg::RecoveredTrades { trades, .. } => break trades.len(),
            _ => {}
        }
    };
    assert_eq!(opening, Some(0), "the chart opened empty");
    assert!(recovered > 0);
}

#[tokio::test]
async fn a_tape_nobody_watches_is_disconnected_and_says_nothing_more() {
    let (script, expected) = golden("start");
    let (url, mut closed) = venue(Script {
        trades: connections(&script["trades"]),
        ..Script::default()
    })
    .await;
    let mut host = Host::start(url, PATIENCE).await;
    host.tape().await;
    heard(&mut host, &expected, "start").await;
    // The day read's own connection has ended; the next to end is the tape's.
    while tokio::time::timeout(Duration::from_millis(300), closed.recv())
        .await
        .is_ok()
    {}
    host.say(HostToPluginMsg::UnsubscribeTape {
        symbol: "BTC".to_owned(),
    })
    .await;
    tokio::time::timeout(PATIENCE, closed.recv())
        .await
        .expect("the venue connection stayed open")
        .unwrap();
    host.assert_quiet().await;
    host.say(HostToPluginMsg::Shutdown).await;
    let end = tokio::time::timeout(PATIENCE, host.lines.next_line()).await;
    assert_eq!(end.expect("it ends").unwrap(), None);
}

/// quantick's side of the comparison reads `golden/manifest.json`, so it is
/// held to `plugin.toml` here.
#[test]
fn the_manifest_says_what_hello_says_and_what_is_recorded() {
    let manifest: PluginManifest = toml::from_str(include_str!("../plugin.toml")).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.id, PLUGIN_ID);
    assert_eq!(manifest.starting_capabilities, CAPABILITIES);
    let recorded: PluginManifest =
        serde_json::from_str(include_str!("golden/manifest.json")).unwrap();
    assert_eq!(manifest, recorded);
}
