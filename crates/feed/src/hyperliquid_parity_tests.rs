//! The built-in Hyperliquid feed beside `plugins/hyperliquid`, deleted with the
//! built-in one.
//!
//! One scripted venue (`plugins/hyperliquid/tests/golden/*.venue.json`) goes
//! through the built-in feed here. The plugin's own tests hold it to
//! `*.plugin.ndjson` for that venue, and here those lines go through the real
//! plugin session, so what reaches the chart is compared on both sides.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_feed_hyperliquid::depth::DepthStatus;
use quantick_feed_hyperliquid::{CANDLE_INTERVAL_1M, ONE_MINUTE_MS};
use quantick_feed_plugin::{
    HostToPluginMsg, PluginManifest, PluginSessionHub, PluginToHostMsg, connect_accepted_stream,
};
use quantick_sources::config::{provider_manifest, starting_capabilities};
use quantick_sources::day_reference::utc_day_start;
use quantick_sources::ohlcv::OhlcvSlice;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;

use super::super::*;

/// Longer than the first reconnect delay, so silence means the script is over.
const QUIET: Duration = Duration::from_secs(2);
/// How long a scripted connection stays up before the venue closes it.
const HELD: Duration = Duration::from_millis(200);

fn golden(file: &str) -> String {
    let path = format!(
        "{}/../../plugins/hyperliquid/tests/golden/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn script(case: &str, kind: &str) -> Vec<Vec<Value>> {
    let venue: Value = serde_json::from_str(&golden(&format!("{case}.venue.json"))).unwrap();
    serde_json::from_value(venue[kind].clone()).unwrap()
}

fn lines(case: &str) -> Vec<String> {
    golden(&format!("{case}.plugin.ndjson"))
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The venue of the plugin's own tests: one list of frames per connection, all
/// but the last closed after them; a candle post answers `rows`.
async fn venue(connections: Vec<Vec<Value>>, rows: Vec<Value>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let shared = Arc::new((connections, rows, AtomicUsize::new(0)));
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let shared = shared.clone();
            tokio::spawn(async move {
                let (connections, rows, next) = &*shared;
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                while let Some(Ok(message)) = socket.next().await {
                    let Message::Text(text) = message else {
                        continue;
                    };
                    let asked: Value = serde_json::from_str(&text).unwrap();
                    if asked["method"] == "post" {
                        let reply = json!({"channel": "post", "data": {"id": asked["id"],
                            "response": {"type": "info", "payload": {"data": rows}}}});
                        let _ = socket.send(Message::Text(reply.to_string())).await;
                    } else if asked["method"] == "subscribe" {
                        let at = next.fetch_add(1, Ordering::SeqCst);
                        for frame in connections.get(at).into_iter().flatten() {
                            let _ = socket.send(Message::Text(frame.to_string())).await;
                        }
                        if at + 1 < connections.len() {
                            // The built-in feed keeps only the latest link
                            // state: a venue gone at once is never seen up.
                            tokio::time::sleep(HELD).await;
                            let _ = socket.close(None).await;
                        }
                    }
                }
            });
        }
    });
    url
}

/// The built-in feed's trades, as `feed_task` drives them.
async fn built_in_tape(case: &str) -> (Vec<FeedEvent>, Vec<FeedNotice>) {
    let url = venue(script(case, "trades"), Vec::new()).await;
    let (tx, mut events) = mpsc::channel(1_024);
    let (notice_tx, mut notices) = mpsc::channel(1_024);
    let (book_tx, _book) = mpsc::channel(1);
    let (ohlcv_tx, _ohlcv) = mpsc::channel(1);
    let mut feed = HyperliquidLoop {
        symbol: "BTC".to_owned(),
        tx,
        book_tx,
        notice_tx,
        book_capture: None,
        ohlcv_tx,
        ohlcv_task: None,
        ever_connected: false,
        recovery_pending: true,
        resumed: false,
    };
    let (live_tx, mut live) = mpsc::channel::<MappedBatch>(64);
    let (connected_tx, mut connected) = watch::channel(false);
    let stream = tokio::spawn(async move {
        run_trades_with_reconnect(
            &url,
            "BTC",
            &live_tx,
            &connected_tx,
            TradeMapper::new("BTC"),
            Backoff::for_feed(TRADE_RECONNECT_SEED),
            crate::idle_timeout::idle_timeout("hyperliquid"),
        )
        .await;
    });
    loop {
        tokio::select! {
            Some(batch) = live.recv() => assert!(feed.on_batch(batch).await.is_continue()),
            Ok(()) = connected.changed() => {
                let up = *connected.borrow_and_update();
                assert!(feed.on_link(up).await.is_continue());
            }
            () = tokio::time::sleep(QUIET) => break,
        }
    }
    stream.abort();
    (drain(&mut events), drain(&mut notices))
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
    let hello = json!({"type": "hello", "protocol": 1, "plugin_id": "hyperliquid",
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
    let (hello, transport) = connect_accepted_stream(stream, "hyperliquid", "secret", QUIET)
        .await
        .unwrap();
    (
        PluginSessionHub::from_transport(hello, transport, None),
        heard,
    )
}

/// An event and all it carries, as text: the port's type prints no `Debug`.
/// One a Hyperliquid feed has no reason to send shows as `other`.
pub(super) fn row(event: &FeedEvent) -> String {
    match event {
        FeedEvent::Backfilled(trades) => format!("backfilled {trades:?}"),
        FeedEvent::LiveBatch(trades) => format!("live {trades:?}"),
        FeedEvent::HistoryPrepended(trades) => format!("older {trades:?}"),
        FeedEvent::Continuity(continuity) => format!("continuity {continuity:?}"),
        FeedEvent::DayReference(day) => format!("day {day:?}"),
        FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice,
        } => format!("candles {interval_ms} {slice:?} {bars:?}"),
        _ => "other".to_owned(),
    }
}

fn rows(events: &[FeedEvent]) -> Vec<String> {
    events.iter().map(row).collect()
}

/// The plugin says `connected` a second time behind the opening backfill, so a
/// tab that joins later is told. A chart takes a repeat as no change.
fn without_repeats(mut notices: Vec<FeedNotice>) -> Vec<FeedNotice> {
    notices.dedup();
    notices
}

#[tokio::test]
async fn the_tape_and_its_notices_reach_the_chart_the_same() {
    for case in ["start", "reconnect"] {
        let (events, notices) = built_in_tape(case).await;
        let (hub, _asked) = recorded_plugin(lines(case), Vec::new(), Vec::new()).await;
        let mut plugin = crate::plugin::spawn_with_hub("BTC", &hub);
        let plugin_events = collect(&mut plugin.events).await;
        assert_eq!(rows(&plugin_events), rows(&events), "{case}");
        let plugin_notices = drain(&mut plugin.notices);
        assert_eq!(without_repeats(plugin_notices), notices, "{case}");
        assert_eq!(
            *plugin.capabilities.borrow(),
            starting_capabilities("hyperliquid"),
            "{case}"
        );
    }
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
async fn the_book_differs_only_in_how_a_dropped_connection_is_named() {
    let url = venue(script("book", "book"), Vec::new()).await;
    let (tx, mut events) = mpsc::channel(64);
    let depth = tokio::spawn(async move {
        let backoff = Backoff::for_feed(DEPTH_RECONNECT_SEED ^ 1);
        run_depth_with_reconnect(&url, "BTC", &tx, 1, backoff).await;
    });
    let built_in: Vec<_> = collect(&mut events).await.iter().map(book_row).collect();
    depth.abort();

    let (hub, _asked) = recorded_plugin(Vec::new(), lines("book"), Vec::new()).await;
    let mut plugin = crate::plugin::spawn_with_hub("BTC", &hub);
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

    // The session says neither why a book went down nor that it is dialling
    // again: the built-in feed says `server_closed`, then `Connecting`.
    let again = format!("status BTC g2 {:?}", DepthStatus::Connecting);
    assert!(built_in.contains(&again), "{built_in:#?}");
    let expected: Vec<_> = built_in
        .iter()
        .filter(|row| **row != again)
        .map(|row| row.replace("server_closed", "plugin_venue"))
        .collect();
    assert_eq!(got, expected);
}

#[tokio::test]
async fn candles_the_day_open_and_an_older_page_reach_the_chart_the_same() {
    let venue_script: Value = serde_json::from_str(&golden("candles.venue.json")).unwrap();
    let candle_rows = venue_script["candles"].as_array().unwrap().clone();
    let url = venue(Vec::new(), candle_rows).await;
    let (from_ms, to_ms) = (1_681_923_599_999, 1_681_923_719_999);
    let history = fetch_candle_history(
        &url,
        "BTC",
        CANDLE_INTERVAL_1M,
        ONE_MINUTE_MS,
        from_ms,
        to_ms,
    )
    .await
    .unwrap();
    let day_start = utc_day_start(history.bars[0].open_time);
    let mut first_of_day = history.bars[0].clone();
    first_of_day.open_time = day_start;
    let (day, _wait) = crate::day_reference::after_read(&[first_of_day], day_start, day_start);
    let built_in = [
        FeedEvent::DayReference(day),
        FeedEvent::OhlcvHistory {
            interval_ms: ONE_MINUTE_MS,
            bars: history.bars.clone(),
            slice: OhlcvSlice::Last {
                complete: history.complete,
            },
        },
        FeedEvent::HistoryPrepended(Vec::new()),
    ];

    let quote = json!({"type": "quote_reference", "symbol": "BTC", "timestamp_ms": day_start,
        "day_open": history.bars[0].open})
    .to_string();
    let candles: Value = serde_json::from_str(&lines("candles")[0]).unwrap();
    let older = json!({"type": "history_prepended", "request_id": 0, "symbol": "BTC",
        "trades": [], "exhausted": true});
    let (hub, _asked) = recorded_plugin(vec![quote], Vec::new(), vec![candles, older]).await;
    let mut plugin = crate::plugin::spawn_with_hub("BTC", &hub);
    let mut got = collect(&mut plugin.events).await;
    for command in [
        FeedCommand::FetchOhlcv {
            interval_ms: ONE_MINUTE_MS,
            span_ms: to_ms - from_ms,
            slice_ms: None,
            before_ms: Some(to_ms),
        },
        FeedCommand::LoadOlder { count: 100 },
    ] {
        plugin.commands.send(command).await.ok().unwrap();
        got.extend(collect(&mut plugin.events).await);
    }
    assert_eq!(rows(&got), rows(&built_in));
}

/// A second built-in tab dials the venue again and opens on its recovery window;
/// a second plugin tab is handed every print the session holds, and the gaps.
/// The last tab closing ends the plugin.
#[tokio::test]
async fn a_tab_that_joins_late_hears_the_whole_tape_and_the_last_one_ends_it() {
    let (hub, mut asked) = recorded_plugin(lines("reconnect"), Vec::new(), Vec::new()).await;
    let mut first = crate::plugin::spawn_with_hub("BTC", &hub);
    let prints = |events: &[FeedEvent]| -> (Vec<i64>, usize) {
        let mut times = Vec::new();
        let mut gaps = 0;
        for event in events {
            match event {
                FeedEvent::Backfilled(trades) | FeedEvent::LiveBatch(trades) => {
                    times.extend(trades.iter().map(|t| t.timestamp_ms));
                }
                FeedEvent::Continuity(_) => gaps += 1,
                other => panic!("unexpected {}", row(other)),
            }
        }
        (times, gaps)
    };
    let heard = prints(&collect(&mut first.events).await);
    let mut late = crate::plugin::spawn_with_hub("BTC", &hub);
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
        symbol: "BTC".to_owned(),
    };
    assert!(said.contains(&unsubscribe), "{said:?}");
    assert_eq!(said.last(), Some(&HostToPluginMsg::Shutdown));
}

/// The plugin's facts are the built-in provider's. What differs is what a
/// program has and a built-in does not.
#[test]
fn the_manifest_carries_the_built_in_facts() {
    let plugin: PluginManifest = serde_json::from_str(&golden("manifest.json")).unwrap();
    let mut expected = provider_manifest("hyperliquid").clone();
    expected.version = plugin.version.clone();
    expected.description = plugin.description.clone();
    expected.command = plugin.command.clone();
    expected.single_connection = true;
    assert_eq!(plugin, expected);
    let frame: PluginToHostMsg = serde_json::from_str(&lines("candles")[0]).unwrap();
    assert!(matches!(frame, PluginToHostMsg::OhlcvHistory { .. }));
}

#[path = "hyperliquid_live_compare_tests.rs"]
mod live;
