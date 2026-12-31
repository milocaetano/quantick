//! The built-in Binance feeds beside `plugins/binance`, deleted with the
//! built-in ones.
//!
//! One scripted venue (`plugins/binance/tests/golden/*.venue.json`) goes
//! through the built-in code here. The plugin's own tests hold it to
//! `*.plugin.ndjson` for that venue, and here those lines go through the real
//! plugin session, so what reaches the chart is compared on both sides.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::SinkExt as _;
use quantick_feed_binance::{KLINE_INTERVAL_1D, KLINE_INTERVAL_1M, ONE_MINUTE_MS};
use quantick_feed_plugin::{
    HostToPluginMsg, PluginManifest, PluginSessionHub, connect_accepted_stream,
};
use quantick_sources::config::starting_capabilities;
use quantick_sources::day_reference::utc_day_start;
use quantick_sources::ohlcv::OhlcvSlice;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

use super::super::*;

const MARKETS: [(BinanceMarket, &str); 2] = [
    (BinanceMarket::Spot, "BTCUSDT"),
    (BinanceMarket::UsdM, "BTCUSDT.p"),
];
/// Longer than the first reconnect delay, so silence means the script is over.
const QUIET: Duration = Duration::from_secs(3);
/// How long a scripted connection stays up before the venue closes it.
const HELD: Duration = Duration::from_millis(200);

fn golden(file: &str) -> String {
    let path = format!(
        "{}/../../plugins/binance/tests/golden/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn script(case: &str) -> Value {
    serde_json::from_str(&golden(&format!("{case}.venue.json"))).unwrap()
}

/// The recorded frames, renamed for the market that is being compared.
fn lines(case: &str, symbol: &str) -> Vec<String> {
    golden(&format!("{case}.plugin.ndjson"))
        .lines()
        .map(|line| line.replace("BTCUSDT", symbol))
        .collect()
}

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

/// The venue of the plugin's own tests: REST, trade sockets and depth sockets on one port.
/// Every connection but the last scripted one of its kind closes after its
/// frames.
async fn venue(script: Value) -> (String, String) {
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
    (format!("http://{address}"), format!("ws://{address}"))
}

/// A plugin that says the recorded lines when asked for what they answer, over
/// the real session. The receiver hears what quantick asked.
async fn recorded_plugin(
    tape: Vec<String>,
    book: Vec<String>,
    replies: Vec<Value>,
) -> (PluginSessionHub, UnboundedReceiver<HostToPluginMsg>) {
    let manifest: PluginManifest = serde_json::from_str(&golden("manifest.json")).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let hello = json!({"type": "hello", "protocol": 1, "plugin_id": "binance",
        "version": "0.1.0", "secret": "secret",
        "capabilities": manifest.starting_capabilities});
    let (asked, heard) = unbounded_channel();
    tokio::spawn(async move {
        let stream = TcpStream::connect(address).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut host = BufReader::new(read).lines();
        let say = |line: String| format!("{line}\n").into_bytes();
        write.write_all(&say(hello.to_string())).await.unwrap();
        let mut replies = replies.into_iter();
        while let Ok(Some(line)) = host.next_line().await {
            let message: HostToPluginMsg = serde_json::from_str(&line).unwrap();
            let _ = asked.send(message.clone());
            let out = match message {
                HostToPluginMsg::Ping { seq } => {
                    vec![json!({"type": "pong", "seq": seq}).to_string()]
                }
                HostToPluginMsg::SubscribeTape { .. } => tape.clone(),
                HostToPluginMsg::SubscribeBook { .. } => book.clone(),
                HostToPluginMsg::FetchOhlcv { request_id, .. }
                | HostToPluginMsg::LoadOlder { request_id, .. } => {
                    let mut reply = replies.next().expect("a scripted reply");
                    reply["request_id"] = json!(request_id);
                    vec![reply.to_string()]
                }
                _ => Vec::new(),
            };
            for line in out {
                write.write_all(&say(line)).await.unwrap();
            }
        }
    });
    let (stream, _) = listener.accept().await.unwrap();
    let (hello, transport) = connect_accepted_stream(stream, "binance", "secret", QUIET)
        .await
        .unwrap();
    (
        PluginSessionHub::from_transport(hello, transport, None),
        heard,
    )
}

/// An event and all it carries, as text: the port's type prints no `Debug`.
/// One these cases have no reason to send shows as `other`.
fn row(event: &FeedEvent) -> String {
    match event {
        FeedEvent::Backfilled(trades) => format!("backfilled {trades:?}"),
        FeedEvent::LiveBatch(trades) => format!("live {trades:?}"),
        FeedEvent::HistoryPrepended(trades) => format!("older {trades:?}"),
        FeedEvent::PriceDecimals(decimals) => format!("decimals {decimals:?}"),
        FeedEvent::DayReference(day) => format!("day {day:?}"),
        FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice,
        } => format!("candles {interval_ms} {slice:?} {bars:?}"),
        _ => "other".to_owned(),
    }
}

/// A trade as the chart reads it. The id is left out: the host numbers a
/// plugin's prints itself, the built-in feed keeps the venue's.
fn print(trade: &Trade) -> String {
    format!(
        "{} {} {} {:?}",
        trade.timestamp_ms, trade.price, trade.quantity, trade.side
    )
}

/// The tape as rows. What fills the opening hole is `Refilled` history from the
/// built-in feed. The protocol takes no history after the opening, so a plugin
/// sends it as prints and it counts as live; it reads as `live` here.
fn tape_rows(events: &[FeedEvent]) -> Vec<String> {
    let rows = |kind: &str, trades: &[Trade]| -> Vec<String> {
        (trades.iter())
            .map(|trade| format!("{kind} {}", print(trade)))
            .collect()
    };
    events
        .iter()
        .flat_map(|event| match event {
            FeedEvent::Backfilled(trades) => rows("history", trades),
            FeedEvent::Refilled(trades) | FeedEvent::LiveBatch(trades) => rows("live", trades),
            FeedEvent::Live(trade) => rows("live", std::slice::from_ref(trade)),
            FeedEvent::HistoryPrepended(trades) => rows("older", trades),
            FeedEvent::Continuity(continuity) => vec![format!("continuity {continuity:?}")],
            // The built-in loop reads these off the real venue whatever the
            // test injects; `candles_and_the_day_open` compares them.
            FeedEvent::DayReference(_) | FeedEvent::PriceDecimals(_) => Vec::new(),
            _ => vec!["other".to_owned()],
        })
        .collect()
}

fn drain<T>(from: &mut mpsc::Receiver<T>) -> Vec<T> {
    std::iter::from_fn(|| from.try_recv().ok()).collect()
}

async fn collect<T>(from: &mut mpsc::Receiver<T>) -> Vec<T> {
    let mut all = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(QUIET, from.recv()).await {
        all.push(item);
    }
    all
}

struct BuiltIn {
    events: mpsc::Receiver<FeedEvent>,
    notices: mpsc::Receiver<FeedNotice>,
    commands: mpsc::Sender<FeedCommand>,
    task: tokio::task::JoinHandle<()>,
}

/// The built-in feed on the scripted venue, as `spawn_market` wires it.
fn built_in(market: BinanceMarket, symbol: &str, rest: &str, ws: &str) -> BuiltIn {
    let (tx, events) = mpsc::channel(4096);
    let (book_tx, _) = mpsc::channel(1);
    let (notice_tx, notices) = mpsc::channel(64);
    let (commands, commands_rx) = mpsc::channel(16);
    let (caps_tx, _) = watch::channel(starting_capabilities(provider_of(market)));
    let source = BinanceSource {
        http: BinanceHttp::with_market_base(market, rest),
        url: agg_trade_url(ws, &market.wire_symbol(symbol)),
        backoff: Backoff::for_feed(0x9E37_79B9_7F4A_7C15),
        idle_timeout: crate::idle_timeout::idle_timeout(provider_of(market)),
    };
    let task = tokio::spawn(feed_task(
        symbol.to_owned(),
        tx,
        book_tx,
        notice_tx,
        caps_tx,
        commands_rx,
        source,
    ));
    BuiltIn {
        events,
        notices,
        commands,
        task,
    }
}

/// The plugin says `connected` again behind a backfill, so a tab that joins
/// later is told. A chart takes a repeat as no change.
fn without_repeats(mut notices: Vec<FeedNotice>) -> Vec<FeedNotice> {
    notices.dedup();
    notices
}

#[tokio::test]
async fn the_tape_and_its_notices_reach_the_chart_the_same() {
    for (market, symbol) in MARKETS {
        let (rest, ws) = venue(script("tape")).await;
        let mut old = built_in(market, symbol, &rest, &ws);
        let events = collect(&mut old.events).await;
        let notices = drain(&mut old.notices);
        old.task.abort();

        let (hub, _asked) = recorded_plugin(lines("tape", symbol), Vec::new(), Vec::new()).await;
        let mut plugin = crate::plugin::spawn_with_hub(symbol, &hub);
        let got = collect(&mut plugin.events).await;
        assert_eq!(tape_rows(&got), tape_rows(&events), "{symbol}");
        assert_eq!(
            without_repeats(drain(&mut plugin.notices)),
            notices,
            "{symbol}"
        );
    }
}

/// An older page on both sides: the same prints, from the plugin's own
/// recorded answer through the session.
#[tokio::test]
async fn an_older_page_is_the_same_prints() {
    let rows: Vec<Value> = (1..=12_000)
        .map(|id| json!([id, "60000.00", "0.001", 1_700_000_000_000_i64 + id, false]))
        .collect();
    let older_of = |events: &[FeedEvent]| -> Vec<String> {
        (events.iter())
            .find_map(|event| match event {
                FeedEvent::HistoryPrepended(trades) => Some(trades.iter().map(print).collect()),
                _ => None,
            })
            .unwrap()
    };
    for (market, symbol) in MARKETS {
        let (rest, ws) = venue(json!({"rows": rows, "trades": [[]]})).await;
        let mut old = built_in(market, symbol, &rest, &ws);
        collect(&mut old.events).await;
        old.commands
            .send(FeedCommand::LoadOlder { count: 100 })
            .await
            .ok()
            .unwrap();
        let events = collect(&mut old.events).await;
        old.task.abort();

        // The page is asked from the chart's oldest print, as the plugin's
        // test asks it: the opening starts at id 3001.
        let oldest = json!({"type": "tape_backfill", "symbol": symbol, "complete": true,
            "trades": [{"timestamp_ms": 1_700_000_003_001_i64, "price": "60000.00",
                "quantity": "0.001", "side": "buy", "trade_id": "3001"}]});
        let page: Value = serde_json::from_str(&lines("older", symbol)[0]).unwrap();
        let (hub, mut asked) =
            recorded_plugin(vec![oldest.to_string()], Vec::new(), vec![page]).await;
        let mut plugin = crate::plugin::spawn_with_hub(symbol, &hub);
        collect(&mut plugin.events).await;
        plugin
            .commands
            .send(FeedCommand::LoadOlder { count: 100 })
            .await
            .ok()
            .unwrap();
        let got = collect(&mut plugin.events).await;
        assert_eq!(older_of(&got), older_of(&events), "{symbol}");
        assert_eq!(older_of(&got).len(), 100, "{symbol}");
        let before = std::iter::from_fn(|| asked.try_recv().ok()).find_map(|said| match said {
            HostToPluginMsg::LoadOlder { before_ms, .. } => Some(before_ms),
            _ => None,
        });
        assert_eq!(before, Some(1_700_000_003_001), "{symbol}");
    }
}

/// Prints the opening missed, stamped with its own last millisecond: a tab
/// that joins later hears every one, and that the feed is connected.
#[tokio::test]
async fn a_late_tab_hears_the_whole_opening_hole_and_that_it_is_connected() {
    let (hub, _asked) = recorded_plugin(lines("hole", "BTCUSDT"), Vec::new(), Vec::new()).await;
    let mut first = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    let prints = |events: &[FeedEvent]| -> Vec<String> {
        (tape_rows(events).iter())
            .map(|row| row.split_once(' ').unwrap().1.to_owned())
            .collect()
    };
    let heard = prints(&collect(&mut first.events).await);
    assert_eq!(heard.len(), 5);
    drain(&mut first.notices);
    let mut late = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    assert_eq!(prints(&collect(&mut late.events).await), heard);
    assert_eq!(drain(&mut late.notices), [FeedNotice::Connected]);
}

/// One book event as a consumer reads it. Levels are sorted: each side builds
/// its snapshot from a map of its own.
fn book_row(event: &DepthEvent) -> String {
    let levels = |levels: &[quantick_orderbook::BookLevel]| {
        let mut rows: Vec<_> = levels.iter().map(|l| (l.price(), l.quantity())).collect();
        rows.sort();
        rows.iter()
            .map(|(p, q)| format!("{}:{}", p.normalize(), q.normalize()))
            .collect::<Vec<_>>()
            .join(",")
    };
    match event {
        DepthEvent::Snapshot {
            symbol,
            generation,
            observed_at_ms,
            effective_at_ms,
            price_step,
            snapshot,
        } => format!(
            "snapshot {symbol} g{generation} {observed_at_ms}/{effective_at_ms} {price_step:?} #{} {:?} [{}][{}]",
            snapshot.last_update_id(),
            snapshot.coverage(),
            levels(snapshot.bids()),
            levels(snapshot.asks()),
        ),
        DepthEvent::Update {
            symbol,
            generation,
            event_time_ms,
            delta,
        } => format!(
            "update {symbol} g{generation} {event_time_ms} #{}..{} [{}][{}]",
            delta.first_update_id(),
            delta.final_update_id(),
            levels(delta.bids()),
            levels(delta.asks()),
        ),
        DepthEvent::Status {
            symbol,
            generation,
            status,
        } => format!("status {symbol} g{generation} {status:?}"),
    }
}

#[tokio::test]
async fn the_book_images_and_changes_are_the_same_and_break_together() {
    for (market, symbol) in MARKETS {
        let (rest, ws) = venue(script("book")).await;
        let (tx, mut events) = mpsc::channel(64);
        let source = BinanceDepthHttp::with_market_base(market, rest);
        let config = DepthSessionConfig {
            market,
            snapshot_limit: 1_000,
            initial_generation: 1,
            ..DepthSessionConfig::default()
        };
        let name = symbol.to_owned();
        let depth = tokio::spawn(async move {
            let backoff = Backoff::for_feed(1);
            run_depth_with_reconnect(&ws, &name, &source, &tx, config, backoff).await;
        });
        let old: Vec<_> = collect(&mut events).await.iter().map(book_row).collect();
        depth.abort();

        // Recorded per market; the futures file already names its symbol.
        let frames = match market {
            BinanceMarket::Spot => lines("book", symbol),
            BinanceMarket::UsdM => (golden("book.futures.plugin.ndjson").lines())
                .map(str::to_owned)
                .collect(),
        };
        let (hub, _asked) = recorded_plugin(Vec::new(), frames, Vec::new()).await;
        let mut plugin = crate::plugin::spawn_with_hub(symbol, &hub);
        plugin
            .commands
            .send(FeedCommand::SetBookCapture {
                enabled: true,
                initial_generation: 1,
            })
            .await
            .ok()
            .unwrap();
        let got: Vec<_> = collect(&mut plugin.book_events)
            .await
            .iter()
            .map(book_row)
            .collect();
        assert_eq!(book_data(&got), book_data(&old), "{symbol}");
        assert_eq!(breaks(&got), breaks(&old), "{symbol}");
    }
}

/// The images and changes alone, without the two things the session does not
/// carry: the local receipt time of a snapshot (the plugin path repeats the
/// venue's time) and the first update id of a change (it sends the last one).
fn book_data(rows: &[String]) -> Vec<String> {
    (rows.iter())
        .filter(|row| !row.starts_with("status"))
        .map(|row| {
            let mut words: Vec<String> = row.split(' ').map(str::to_owned).collect();
            if words[0] == "snapshot" {
                words[3] = words[3].split_once('/').unwrap().1.to_owned();
            } else {
                words[4] = format!("#{}", words[4].rsplit_once("..").unwrap().1);
            }
            words.join(" ")
        })
        .collect()
}

/// Which captures were dropped. The reason is the plugin's own to log:
/// `book_down` names none, and `Buffering` and `SnapshotFetching` have no
/// frame either.
fn breaks(rows: &[String]) -> Vec<String> {
    (rows.iter())
        .filter(|row| row.contains(" Resyncing ") || row.contains(" Disconnected "))
        .map(|row| row.split(" {").next().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn candles_the_day_open_and_the_price_tick_reach_the_chart_the_same() {
    let (from_ms, to_ms) = (1_681_923_599_999, 1_681_923_719_999);
    for (market, symbol) in MARKETS {
        let (rest, _ws) = venue(script("candles")).await;
        let klines = BinanceKlineHttp::with_market_base(market, rest);
        let history = fetch_history(
            &klines,
            symbol,
            KLINE_INTERVAL_1M,
            ONE_MINUTE_MS,
            from_ms,
            to_ms,
        )
        .await;
        // The built-in feed's own readers of the references, on the venue of
        // the plugin's recording.
        let (rest, _ws) = venue(script("references")).await;
        let tick = BinanceDepthHttp::with_market_base(market, rest.clone())
            .fetch_price_step(symbol)
            .await
            .unwrap()
            .unwrap();
        let today = utc_day_start(crate::clock::wall_clock_ms());
        let daily = fetch_history(
            &BinanceKlineHttp::with_market_base(market, rest),
            symbol,
            KLINE_INTERVAL_1D,
            quantick_sources::ohlcv::OHLCV_DAILY_INTERVAL_MS,
            today,
            crate::clock::wall_clock_ms(),
        )
        .await;
        let (day, _wait) = crate::day_reference::after_read(&daily.bars, today, today);
        let built_in = [
            FeedEvent::PriceDecimals(decimals_of_tick(tick)),
            FeedEvent::DayReference(day),
            FeedEvent::OhlcvHistory {
                interval_ms: ONE_MINUTE_MS,
                bars: history.bars.clone(),
                slice: OhlcvSlice::Last {
                    complete: history.complete,
                },
            },
        ];

        // The recording names a day of its own; today's takes its place.
        let references = lines("references", symbol)
            .into_iter()
            .map(|line| line.replace("1700006400000", &today.to_string()))
            .collect();
        let candles: Value = serde_json::from_str(&lines("candles", symbol)[0]).unwrap();
        let (hub, _asked) = recorded_plugin(references, Vec::new(), vec![candles]).await;
        let mut plugin = crate::plugin::spawn_with_hub(symbol, &hub);
        let mut got = collect(&mut plugin.events).await;
        let command = FeedCommand::FetchOhlcv {
            interval_ms: ONE_MINUTE_MS,
            span_ms: to_ms - from_ms,
            slice_ms: None,
            before_ms: Some(to_ms),
        };
        plugin.commands.send(command).await.ok().unwrap();
        got.extend(collect(&mut plugin.events).await);
        let shown = |events: &[FeedEvent]| -> Vec<String> { events.iter().map(row).collect() };
        assert_eq!(shown(&got), shown(&built_in), "{symbol}");
    }
}

/// A second built-in tab dials the venue again and reads its own history; a
/// second plugin tab is handed every print the session holds, and the gaps.
#[tokio::test]
async fn a_tab_that_joins_late_hears_the_whole_tape_and_the_last_one_ends_it() {
    let (hub, mut asked) = recorded_plugin(lines("tape", "BTCUSDT"), Vec::new(), Vec::new()).await;
    let mut first = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    let prints = |events: &[FeedEvent]| -> (Vec<String>, usize) {
        let gaps = (events.iter())
            .filter(|event| matches!(event, FeedEvent::Continuity(_)))
            .count();
        let prints = tape_rows(events)
            .into_iter()
            .filter(|row| !row.starts_with("continuity"))
            .map(|row| row.split_once(' ').unwrap().1.to_owned())
            .collect();
        (prints, gaps)
    };
    let heard = prints(&collect(&mut first.events).await);
    let mut late = crate::plugin::spawn_with_hub("BTCUSDT", &hub);
    let joined = collect(&mut late.events).await;
    assert!(matches!(joined.first(), Some(FeedEvent::Backfilled(_))));
    assert_eq!(prints(&joined), heard);
    assert_eq!(drain(&mut late.notices), [FeedNotice::Connected]);

    drop((first, late));
    let mut said = Vec::new();
    while let Ok(Some(message)) = tokio::time::timeout(QUIET, asked.recv()).await {
        said.push(message);
    }
    let unsubscribe = HostToPluginMsg::UnsubscribeTape {
        symbol: "BTCUSDT".to_owned(),
    };
    assert!(said.contains(&unsubscribe), "{said:?}");
    assert_eq!(said.last(), Some(&HostToPluginMsg::Shutdown));
}

/// Each feed the plugin offers has the facts of the built-in one. What differs
/// is what a program has and a built-in does not.
#[test]
fn the_manifest_carries_the_built_in_facts_of_both_feeds() {
    let plugin: PluginManifest = serde_json::from_str(&golden("manifest.json")).unwrap();
    for (id, name, short_name) in [
        ("binance", "Binance", "BIN"),
        ("binance-futures", "Binance USD-M perpetual", "BINF"),
    ] {
        let built_in = quantick_sources::config::provider_manifest(id);
        let offered = (plugin.offered_feeds().into_iter())
            .find(|feed| feed.id == id)
            .unwrap_or_else(|| panic!("{id} is offered"));
        // The names are the shipped configuration's.
        assert_eq!(
            (offered.name.as_str(), offered.short_name.as_deref()),
            (name, Some(short_name))
        );
        assert_eq!(
            offered.symbol_suffix,
            built_in
                .feeds
                .first()
                .and_then(|feed| feed.symbol_suffix.clone()),
            "{id}"
        );
        let mut expected = built_in.clone();
        expected.id = plugin.id.clone();
        expected.name = plugin.name.clone();
        expected.short_name = plugin.short_name.clone();
        expected.version = plugin.version.clone();
        expected.description = plugin.description.clone();
        expected.command = plugin.command.clone();
        expected.single_connection = true;
        expected.feeds = plugin.feeds.clone();
        assert_eq!(plugin, expected, "{id}");
    }
}

#[path = "binance_live_compare_tests.rs"]
mod live;

#[path = "binance_resume_tests.rs"]
mod resume;
