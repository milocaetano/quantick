//! The plugin between a scripted venue and a scripted quantick, both on
//! loopback. `golden/<case>.venue.json` is what the venue says (a print is
//! `[id, price, quantity, time, buyer is maker]`, one list per connection);
//! `golden/<case>.plugin.ndjson` is what the plugin then says, the same lines
//! quantick's own side of the comparison reads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::SinkExt as _;
use quantick_plugin_binance::{CAPABILITIES, Options, PLUGIN_ID, Venue, run};
use quantick_plugin_protocol::{HostToPluginMsg, PluginToHostMsg};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

const PATIENCE: Duration = Duration::from_secs(10);
/// How long a scripted connection stays up before the venue closes it.
const HELD: Duration = Duration::from_millis(200);

fn rest_print(row: &Value) -> Value {
    json!({"a": row[0], "p": row[1], "q": row[2], "f": row[0], "l": row[0], "T": row[3],
        "m": row[4], "M": true})
}

fn ws_print(row: &Value) -> Value {
    let mut print = rest_print(row);
    print["e"] = json!("aggTrade");
    print["s"] = json!("BTCUSDT");
    print["E"] = row[3].clone();
    print
}

fn number(path: &str, key: &str) -> Option<i64> {
    let value = path.split(&format!("{key}=")).nth(1)?;
    value.split('&').next()?.parse().ok()
}

/// The refusal scripted for a page asked for below the opening, if any: the
/// status and the venue's body, spent after `times` answers.
fn refusal(script: &Value, path: &str, spent: &AtomicUsize) -> Option<(String, String)> {
    let refused = script.get("refuse")?;
    let from = number(path, "fromId")?;
    let times = refused["times"].as_u64().unwrap_or(u64::MAX) as usize;
    (from < refused["below"].as_i64().unwrap() && spent.fetch_add(1, Ordering::SeqCst) < times)
        .then(|| {
            let status = refused["status"].as_str().unwrap().to_owned();
            (status, refused["body"].to_string())
        })
}

/// What one REST request is answered with.
fn rest_body(script: &Value, path: &str) -> Value {
    if path.contains("/aggTrades") {
        let rows = script["rows"].as_array().cloned().unwrap_or_default();
        let limit = number(path, "limit").unwrap_or(500) as usize;
        let id = |row: &Value| row[0].as_i64().unwrap();
        // What traded after `newest` is served only when asked for by id.
        let newest = script["newest"].as_i64().unwrap_or(i64::MAX);
        let page: Vec<&Value> = if let Some(from) = number(path, "fromId") {
            (rows.iter())
                .filter(|r| id(r) >= from && (from > newest || id(r) <= newest))
                .take(limit)
                .collect()
        } else {
            let end = number(path, "endTime").unwrap_or(i64::MAX);
            let held: Vec<&Value> = (rows.iter())
                .filter(|r| id(r) <= newest && r[3].as_i64().unwrap() <= end)
                .collect();
            held[held.len().saturating_sub(limit)..].to_vec()
        };
        page.iter().map(|row| rest_print(row)).collect()
    } else if path.contains("/depth") {
        script["snapshot"].clone()
    } else if path.contains("/klines") && !path.contains("interval=1d") {
        script.get("klines").cloned().unwrap_or_else(|| json!([]))
    } else if path.contains("/klines") {
        json!([])
    } else {
        json!({"symbols": []})
    }
}

async fn serve_rest(mut socket: TcpStream, script: Arc<Value>, spent: Arc<AtomicUsize>) {
    let mut request = Vec::new();
    let mut buffer = [0; 4096];
    while !request.windows(4).any(|part| part == b"\r\n\r\n") {
        let count = socket.read(&mut buffer).await.unwrap_or(0);
        if count == 0 {
            return;
        }
        request.extend_from_slice(&buffer[..count]);
    }
    let request = String::from_utf8_lossy(&request);
    let path = request.split_whitespace().nth(1).unwrap_or_default();
    let (status, body) = refusal(&script, path, &spent)
        .unwrap_or_else(|| ("200 OK".to_owned(), rest_body(&script, path).to_string()));
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(reply.as_bytes()).await;
}

/// A venue on loopback: REST, trade sockets and depth sockets on one port.
/// Every connection but the last scripted one of its kind closes after its
/// frames.
async fn venue(script: Value) -> Venue {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let script = Arc::new(script);
    let used = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
    let spent = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (script, used, spent) = (script.clone(), used.clone(), spent.clone());
            tokio::spawn(async move {
                let mut head = [0; 64];
                let seen = stream.peek(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..seen]).into_owned();
                let depth = head.contains("@depth");
                if !depth && !head.contains("@aggTrade") {
                    return serve_rest(stream, script, spent).await;
                }
                let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let (kind, next) = if depth {
                    ("depth", &used.1)
                } else {
                    ("trades", &used.0)
                };
                let at = next.fetch_add(1, Ordering::SeqCst);
                let empty = Vec::new();
                let lists = script[kind].as_array().unwrap_or(&empty);
                // The snapshot is asked for once the socket is up.
                for frame in lists.get(at).and_then(Value::as_array).unwrap_or(&empty) {
                    let frame = if depth {
                        frame.clone()
                    } else {
                        ws_print(frame)
                    };
                    let _ = socket.send(Message::Text(frame.to_string())).await;
                }
                tokio::time::sleep(HELD).await;
                if at + 1 < lists.len() {
                    let _ = socket.close(None).await;
                } else {
                    std::future::pending::<()>().await;
                }
            });
        }
    });
    let ws = format!("ws://{address}");
    Venue {
        rest: format!("http://{address}"),
        trade_ws: ws.clone(),
        depth_ws: ws,
    }
}

struct Host {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Host {
    /// Start the plugin against `script`'s venue, for both markets.
    async fn start(script: Value) -> Self {
        let venue = venue(script).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let options = Options {
            host_addr: listener.local_addr().unwrap().to_string(),
            token: "secret".to_owned(),
            spot: venue.clone(),
            futures: venue,
            book_depth: 1_000,
        };
        tokio::spawn(run(options));
        let (stream, _) = listener.accept().await.unwrap();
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

    /// Every frame until `quiet` passes without one, a batch of prints as the
    /// prints it carries (how they were grouped is chance). The references are
    /// left out: they are read beside the tape, on the wall clock.
    async fn heard(&mut self, quiet: Duration) -> Vec<PluginToHostMsg> {
        let mut frames = Vec::new();
        while let Ok(line) = tokio::time::timeout(quiet, self.lines.next_line()).await {
            match serde_json::from_str(&line.unwrap().unwrap()).unwrap() {
                PluginToHostMsg::TradesBatch { symbol, trades } => {
                    frames.extend(trades.into_iter().map(|trade| PluginToHostMsg::Trade {
                        symbol: symbol.clone(),
                        trade,
                    }));
                }
                PluginToHostMsg::QuoteReference { .. } => {}
                frame => frames.push(frame),
            }
        }
        frames
    }
}

fn golden_path(file: &str) -> String {
    format!("{}/tests/golden/{file}", env!("CARGO_MANIFEST_DIR"))
}

fn script(case: &str) -> Value {
    let path = golden_path(&format!("{case}.venue.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

fn matches_said(case: &str, frames: &[PluginToHostMsg]) {
    let path = golden_path(&format!("{case}.plugin.ndjson"));
    let said: String = (frames.iter())
        .map(|frame| serde_json::to_string(frame).unwrap() + "\n")
        .collect();
    if std::env::var_os("QUANTICK_BLESS").is_some() {
        std::fs::write(&path, &said).unwrap();
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let expected: Vec<PluginToHostMsg> = (text.lines())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(frames, expected, "{case}");
}

/// Longer than the first reconnect delay.
const QUIET: Duration = Duration::from_secs(3);

/// The opening, the hole the first live print shows, a reconnect with nothing
/// missed and one with three prints missed.
#[tokio::test]
async fn a_tape_is_what_the_recording_says_through_every_reconnect() {
    for symbol in ["BTCUSDT", "BTCUSDT.p"] {
        let mut host = Host::start(script("tape")).await;
        host.say(HostToPluginMsg::SubscribeTape {
            symbol: symbol.to_owned(),
            backfill_count: Some(1_000),
        })
        .await;
        let frames = host.heard(QUIET).await;
        if symbol == "BTCUSDT" {
            matches_said("tape", &frames);
        } else {
            let spot = std::fs::read_to_string(golden_path("tape.plugin.ndjson")).unwrap();
            let got: String = (frames.iter())
                .map(|frame| serde_json::to_string(frame).unwrap() + "\n")
                .collect();
            assert_eq!(got, spot.replace("BTCUSDT", "BTCUSDT.p"));
        }
    }
}

/// USD-M names each update's predecessor, so a broken chain reads differently
/// there and has a recording of its own.
#[tokio::test]
async fn a_book_out_of_sequence_is_dropped_said_and_rebuilt() {
    for (symbol, case) in [("BTCUSDT", "book"), ("BTCUSDT.p", "book.futures")] {
        let mut host = Host::start(script("book")).await;
        host.say(HostToPluginMsg::SubscribeBook {
            symbol: symbol.to_owned(),
            depth: None,
        })
        .await;
        let frames = host.heard(QUIET).await;
        matches_said(case, &frames);
    }
}

#[tokio::test]
async fn candle_requests_are_each_answered_in_turn() {
    let mut host = Host::start(script("candles")).await;
    for (request_id, interval_ms) in [(1, 60_000), (2, 90_000)] {
        host.say(HostToPluginMsg::FetchOhlcv {
            request_id,
            symbol: "BTCUSDT".to_owned(),
            interval_ms,
            span_ms: 120_000,
            before_ms: Some(1_681_923_719_999),
        })
        .await;
    }
    matches_said("candles", &host.heard(QUIET).await);
}

/// An older page is named by the id of the oldest print the chart holds, and by
/// time alone where it holds none at that time.
#[tokio::test]
async fn an_older_page_starts_under_the_oldest_print_held() {
    let rows: Vec<Value> = (1..=12_000)
        .map(|id| json!([id, "60000.00", "0.001", 1_700_000_000_000_i64 + id, false]))
        .collect();
    let mut host = Host::start(json!({"rows": rows, "trades": [[]]})).await;
    host.say(HostToPluginMsg::SubscribeTape {
        symbol: "BTCUSDT".to_owned(),
        backfill_count: Some(1_000),
    })
    .await;
    let opening: Vec<_> = (host.heard(QUIET).await.into_iter())
        .find_map(|frame| match frame {
            PluginToHostMsg::TapeBackfill { trades, .. } => Some(trades),
            _ => None,
        })
        .unwrap();
    assert_eq!(opening.len(), 9_000);
    let oldest = opening[0].timestamp_ms;
    assert_eq!(oldest, 1_700_000_003_001);

    // One millisecond later than the oldest print: no print is held there.
    for (request_id, before_ms, by_id, newest) in
        [(7, oldest, true, 3_000), (8, oldest - 500, false, 2_500)]
    {
        host.say(HostToPluginMsg::LoadOlder {
            request_id,
            symbol: "BTCUSDT".to_owned(),
            before_ms,
            count: 100,
        })
        .await;
        let frames = host.heard(QUIET).await;
        let [
            PluginToHostMsg::HistoryPrepended {
                trades,
                by_trade_id,
                exhausted,
                ..
            },
        ] = frames.as_slice()
        else {
            panic!("one page: {frames:?}");
        };
        let ids: Vec<u64> = (trades.iter())
            .map(|t| t.trade_id.clone().unwrap().parse().unwrap())
            .collect();
        assert_eq!(
            (ids.len(), ids.last(), *by_trade_id, *exhausted),
            (100, Some(&newest), by_id, false)
        );
    }
}

/// The page a refusal answers: held back while the venue asks for silence,
/// empty when it fails, and the end of paging where USD-M retains no more.
/// Each case has a venue of its own, so one host's silence quiets no other.
#[tokio::test]
async fn a_refused_older_page_is_waited_out_or_answered_empty() {
    let rows: Vec<Value> = (1..=12_000)
        .map(|id| json!([id, "60000.00", "0.001", 1_700_000_000_000_i64 + id, false]))
        .collect();
    for (symbol, status, code, times, expected) in [
        ("BTCUSDT", "429 Too Many Requests", -1003, 1, (100, false)),
        ("BTCUSDT", "500 Internal Server Error", -1000, 9, (0, false)),
        ("BTCUSDT.p", "400 Bad Request", -4166, 9, (0, true)),
    ] {
        let refuse = json!({"below": 3_001, "status": status, "times": times,
            "body": {"code": code, "msg": "no"}});
        let mut host = Host::start(json!({"rows": rows, "trades": [[]], "refuse": refuse})).await;
        host.say(HostToPluginMsg::SubscribeTape {
            symbol: symbol.to_owned(),
            backfill_count: None,
        })
        .await;
        host.heard(QUIET).await;
        host.say(HostToPluginMsg::LoadOlder {
            request_id: 1,
            symbol: symbol.to_owned(),
            before_ms: 1_700_000_003_001,
            count: 100,
        })
        .await;
        let mut frames = host.heard(QUIET).await;
        let Some(PluginToHostMsg::HistoryPrepended {
            trades, exhausted, ..
        }) = frames.pop()
        else {
            panic!("{status}: the request is answered: {frames:?}");
        };
        assert_eq!((trades.len(), exhausted), expected, "{status}");
        // The limit is said ahead of the page that reached it.
        match frames.as_slice() {
            [] => assert!(!exhausted),
            [PluginToHostMsg::SymbolCapabilities { capabilities, .. }] => {
                assert!(exhausted && capabilities.history_retention_reached);
            }
            other => panic!("{status}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_venue_that_answers_nothing_never_holds_back_quantick() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = silent.local_addr().unwrap();
    let dead = Venue {
        rest: format!("http://{address}"),
        trade_ws: format!("ws://{address}"),
        depth_ws: format!("ws://{address}"),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    tokio::spawn(run(Options {
        host_addr: listener.local_addr().unwrap().to_string(),
        token: "secret".to_owned(),
        spot: dead.clone(),
        futures: dead,
        book_depth: 1_000,
    }));
    let (stream, _) = listener.accept().await.unwrap();
    let (read, writer) = stream.into_split();
    let mut host = Host {
        lines: BufReader::new(read).lines(),
        writer,
    };
    host.next().await;
    host.say(HostToPluginMsg::SubscribeTape {
        symbol: "BTCUSDT".to_owned(),
        backfill_count: None,
    })
    .await;
    host.say(HostToPluginMsg::Ping { seq: 1 }).await;
    assert_eq!(host.next().await, PluginToHostMsg::Pong { seq: 1 });
    host.say(HostToPluginMsg::Shutdown).await;
    assert_eq!(host.lines.next_line().await.unwrap(), None);
}
