//! The plugin between a scripted venue and a scripted quantick, both on
//! loopback. `golden/<case>.venue.json` is what the venue says (a print is
//! `[id, price, quantity, time, buyer is maker]`, one list per connection);
//! `golden/<case>.plugin.ndjson` is what the plugin then says.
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

/// Whether this `exchangeInfo` request is one the script fails.
fn metadata_refused(script: &Value, path: &str, asked: &AtomicUsize) -> bool {
    let times = script["exchange_info"]["refuse"].as_u64().unwrap_or(0) as usize;
    path.contains("/exchangeInfo") && asked.fetch_add(1, Ordering::SeqCst) < times
}

/// The venue's `exchangeInfo`, listing the asked symbol when the script names
/// its tick.
fn exchange_info(script: &Value, path: &str) -> Value {
    let Some(tick) = script["exchange_info"]["tick"].as_str() else {
        return json!({"symbols": []});
    };
    let symbol = path.split("symbol=").nth(1).unwrap_or_default();
    json!({"symbols": [{"symbol": symbol.split('&').next(),
        "filters": [{"filterType": "PRICE_FILTER", "tickSize": tick}]}]})
}

/// The daily candle of the day asked for, when the script names its open.
fn daily(script: &Value, path: &str) -> Value {
    let Some(open) = script["day_open"].as_str() else {
        return json!([]);
    };
    let start = number(path, "startTime").unwrap();
    json!([[
        start,
        open,
        open,
        open,
        open,
        "1",
        start + 86_399_999,
        "1",
        1,
        "0.5",
        "1",
        "0"
    ]])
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
        daily(script, path)
    } else {
        exchange_info(script, path)
    }
}

async fn serve_rest(mut socket: TcpStream, script: Arc<Value>, spent: Arc<[AtomicUsize; 2]>) {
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
    if path.contains("/klines") && !path.contains("interval=1d") {
        let delay = script["delay_klines_ms"].as_u64().unwrap_or(0);
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    let unlisted = (script["unlisted"].as_str())
        .is_some_and(|symbol| path.contains(&format!("symbol={symbol}&")));
    let (status, body) = refusal(&script, path, &spent[0]).unwrap_or_else(|| {
        if unlisted || metadata_refused(&script, path, &spent[1]) {
            let body = json!({"code": -1121, "msg": "Invalid symbol."});
            ("400 Bad Request".to_owned(), body.to_string())
        } else {
            ("200 OK".to_owned(), rest_body(&script, path).to_string())
        }
    });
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
    let spent = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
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

    async fn tape(&mut self, symbol: &str) {
        self.say(HostToPluginMsg::SubscribeTape {
            symbol: symbol.to_owned(),
            backfill_count: Some(1_000),
        })
        .await;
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
    /// prints it carries (how they were grouped is chance).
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
        if request_id == 7 {
            // The older page is recorded too.
            matches_said("older", &frames);
        }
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
        // Refused twice: once to the opening, once to the page asked.
        ("BTCUSDT.p", "400 Bad Request", -4166, 2, (0, true)),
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
        if exhausted {
            // The boundary is known: the venue, which would answer a second
            // ask with a page, is not asked.
            host.say(HostToPluginMsg::LoadOlder {
                request_id: 2,
                symbol: symbol.to_owned(),
                before_ms: 1_700_000_003_001,
                count: 100,
            })
            .await;
            let again = host.heard(QUIET).await;
            assert!(
                matches!(again.as_slice(), [PluginToHostMsg::HistoryPrepended {
                    trades, exhausted: true, ..
                }] if trades.is_empty()),
                "{again:?}"
            );
        }
    }
}

/// Across reconnects a print the session holds is not sent again, one it has
/// never seen is, one too old to check stays off the tape, and each disorder is
/// labelled. A hole the venue does not return by id stays marked.
#[tokio::test]
async fn reconnects_never_repeat_a_print_and_label_every_disorder() {
    let row = |id: i64| json!([id, "81200.10", "0.001", id * 1_000, false]);
    let rows: Vec<Value> = (1_000..2_000).map(row).collect();
    let window = quantick_plugin_binance::admission::RECONNECT_ID_WINDOW as i64;
    let newest = 999 + window + 1;
    let trades = json!([
        [row(1_999), row(2_001), row(2_000), row(2_001)],
        [row(2_000), row(newest), row(999), row(newest + 1)],
    ]);
    for symbol in ["BTCUSDT", "BTCUSDT.p"] {
        let script = json!({"rows": rows, "newest": 1_999, "trades": trades});
        let mut host = Host::start(script).await;
        host.tape(symbol).await;
        let frames = host.heard(QUIET).await;
        let heard = prints(&frames);
        assert_eq!(heard.len(), 1_004, "{symbol}");
        let after = [2_001, 2_000, newest, newest + 1].map(|id| id.to_string());
        assert_eq!(heard[1_000..], after, "{symbol}");
        let (mut missing, mut disordered) = (0, 0);
        for frame in &frames {
            if let PluginToHostMsg::TapeGap {
                missing_messages,
                non_monotonic,
                ..
            } = frame
            {
                missing += missing_messages.unwrap();
                disordered += u32::from(*non_monotonic);
            }
        }
        assert_eq!(missing, 1 + (newest - 2_002) as u64, "{symbol}");
        assert_eq!(disordered, 4, "{symbol}");
    }
}

fn prints(frames: &[PluginToHostMsg]) -> Vec<String> {
    (frames.iter())
        .flat_map(|frame| match frame {
            PluginToHostMsg::TapeBackfill { trades, .. }
            | PluginToHostMsg::RecoveredTrades { trades, .. } => trades.clone(),
            PluginToHostMsg::Trade { trade, .. } => vec![trade.clone()],
            _ => Vec::new(),
        })
        .map(|trade| trade.trade_id.unwrap())
        .collect()
}

/// Prints recovered after the opening follow it as recovered ones, history to the
/// chart: the host's kept tape drops what a second backfill repeats of its newest
/// millisecond.
#[tokio::test]
async fn the_opening_hole_follows_the_backfill_as_prints() {
    let mut host = Host::start(script("hole")).await;
    host.tape("BTCUSDT").await;
    let frames = host.heard(QUIET).await;
    let backfills = (frames.iter())
        .filter(|frame| matches!(frame, PluginToHostMsg::TapeBackfill { .. }))
        .count();
    assert_eq!(backfills, 1, "{frames:?}");
    assert_eq!(prints(&frames), ["1", "2", "3", "4", "5"]);
    matches_said("hole", &frames);
}

/// A day of the venue's own, so that the recording does not age.
const RECORDED_DAY_MS: i64 = 1_700_006_400_000;

#[tokio::test]
async fn a_tape_is_told_the_price_tick_and_the_days_open() {
    let mut host = Host::start(script("references")).await;
    host.tape("BTCUSDT").await;
    let mut frames = host.heard(QUIET).await;
    frames.retain(|frame| matches!(frame, PluginToHostMsg::QuoteReference { .. }));
    for frame in &mut frames {
        if let PluginToHostMsg::QuoteReference {
            timestamp_ms,
            day_open: Some(_),
            ..
        } = frame
        {
            assert_eq!(*timestamp_ms % 86_400_000, 0);
            *timestamp_ms = RECORDED_DAY_MS;
        }
    }
    // The two are read side by side: the tick is put first.
    frames.sort_by_key(|frame| {
        matches!(
            frame,
            PluginToHostMsg::QuoteReference {
                day_open: Some(_),
                ..
            }
        )
    });
    matches_said("references", &frames);
}

/// An offline start or one refusal must not leave a chart without decimals.
#[tokio::test]
async fn a_price_tick_missed_at_subscribe_comes_with_the_book() {
    let mut script = script("book");
    script["exchange_info"]["refuse"] = json!(1);
    let mut host = Host::start(script).await;
    host.tape("BTCUSDT").await;
    let tape = host.heard(QUIET).await;
    assert!(
        !(tape.iter()).any(|f| matches!(f, PluginToHostMsg::QuoteReference { .. })),
        "{tape:?}"
    );
    host.say(HostToPluginMsg::SubscribeBook {
        symbol: "BTCUSDT".to_owned(),
        depth: None,
    })
    .await;
    let book = host.heard(QUIET).await;
    assert!(
        matches!(
            book.as_slice(),
            [
                PluginToHostMsg::QuoteReference {
                    tick_size: Some(_),
                    ..
                },
                PluginToHostMsg::BookSnapshot { .. },
                ..
            ]
        ),
        "{book:?}"
    );
}

#[tokio::test]
async fn a_symbol_subscribed_again_opens_again_and_only_once() {
    let mut host = Host::start(json!({"rows": script("hole")["rows"], "trades": [[]]})).await;
    host.tape("BTCUSDT").await;
    let first = prints(&host.heard(QUIET).await);
    host.say(HostToPluginMsg::UnsubscribeTape {
        symbol: "BTCUSDT".to_owned(),
    })
    .await;
    host.tape("BTCUSDT").await;
    let again = host.heard(QUIET).await;
    assert_eq!(first, ["1", "2", "3", "4", "5"]);
    assert_eq!(prints(&again), first);
}

#[tokio::test]
async fn an_unsubscribed_symbol_has_its_candles_dropped() {
    let mut script = script("candles");
    script["delay_klines_ms"] = json!(1_000);
    let mut host = Host::start(script).await;
    host.say(HostToPluginMsg::FetchOhlcv {
        request_id: 1,
        symbol: "BTCUSDT".to_owned(),
        interval_ms: 60_000,
        span_ms: 120_000,
        before_ms: Some(1_681_923_719_999),
    })
    .await;
    host.say(HostToPluginMsg::UnsubscribeTape {
        symbol: "BTCUSDT".to_owned(),
    })
    .await;
    assert_eq!(host.heard(QUIET).await, []);
}

#[tokio::test]
async fn one_symbol_failing_leaves_the_other_alone() {
    let mut script = script("hole");
    script["unlisted"] = json!("NOPEUSDT");
    let mut host = Host::start(script).await;
    host.tape("BTCUSDT").await;
    host.tape("NOPEUSDT").await;
    let frames = host.heard(QUIET).await;
    let of = |wanted: &str| -> Vec<PluginToHostMsg> {
        (frames.iter())
            .filter(|frame| match frame {
                PluginToHostMsg::TapeBackfill { symbol, .. }
                | PluginToHostMsg::RecoveredTrades { symbol, .. }
                | PluginToHostMsg::Trade { symbol, .. } => symbol == wanted,
                _ => false,
            })
            .cloned()
            .collect()
    };
    assert_eq!(prints(&of("BTCUSDT")), ["1", "2", "3", "4", "5"]);
    assert_eq!(prints(&of("NOPEUSDT")), [""; 0]);
    assert_eq!(of("NOPEUSDT").len(), 1, "its chart opens empty: {frames:?}");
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
