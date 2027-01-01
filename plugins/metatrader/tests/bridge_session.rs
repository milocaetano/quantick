//! A fake quantick on one side of the plugin, a fake bridge on the other, over
//! real loopback sockets. Every port is one the system picks: nothing here
//! dials the bridge's usual port, a terminal or a running quantick.

use std::collections::BTreeMap;
use std::time::Duration;

use quantick_engine::{Side, Trade};
use quantick_feed_mt5::{Mt5Event, Mt5Status, ServerConfig, run_bridge_server};
use quantick_orderbook::{BookLevel, DepthEvent};
use quantick_plugin_metatrader::{Options, Settings, run};
use quantick_plugin_protocol::{
    Decimal, HostToPluginMsg, PluginBookLevelWire, PluginNoticeLevel, PluginToHostMsg,
    PluginTradeSide, PluginTradeWire,
};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;

const WIN: &str = include_str!("../../../crates/feed-mt5/tests/fixtures/win_ticks.ndjson");
const US500: &str =
    include_str!("../../../crates/feed-mt5/tests/fixtures/us500_quote_ticks.ndjson");
const WAIT: Duration = Duration::from_secs(10);

/// `(time, price, quantity, is a buy)`.
type Print = (i64, Decimal, Decimal, bool);
/// Levels as `(price, quantity)`, one side after the other.
type Book = (Vec<(Decimal, Decimal)>, Vec<(Decimal, Decimal)>);

struct Quantick {
    lines: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
}

impl Quantick {
    async fn start() -> Self {
        let host = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let options = Options {
            host_addr: host.local_addr().expect("addr").to_string(),
            token: "secret".to_owned(),
            settings: Settings {
                listen_addr: "127.0.0.1:0".to_owned(),
                ..Settings::default()
            },
        };
        tokio::spawn(run(options));
        let (stream, _) = timeout(WAIT, host.accept())
            .await
            .expect("in time")
            .expect("dial");
        let (read, write) = stream.into_split();
        let mut quantick = Self {
            lines: BufReader::new(read).lines(),
            write,
        };
        let hello = quantick.next().await;
        assert!(
            matches!(&hello, PluginToHostMsg::Hello { plugin_id, secret, execution: None, .. }
                if plugin_id == "metatrader5" && secret == "secret"),
            "{hello:?}"
        );
        quantick
    }

    async fn say(&mut self, message: HostToPluginMsg) {
        let line = serde_json::to_string(&message).expect("encode") + "\n";
        self.write.write_all(line.as_bytes()).await.expect("write");
    }

    async fn next(&mut self) -> PluginToHostMsg {
        let line = timeout(WAIT, self.lines.next_line())
            .await
            .expect("a frame in time")
            .expect("read")
            .expect("open");
        serde_json::from_str(&line).expect("a protocol frame")
    }

    /// Every frame up to and including the first `last` picks.
    async fn until(&mut self, last: impl Fn(&PluginToHostMsg) -> bool) -> Vec<PluginToHostMsg> {
        let mut seen = Vec::new();
        loop {
            seen.push(self.next().await);
            if last(seen.last().expect("pushed")) {
                return seen;
            }
        }
    }

    /// Subscribe `symbol` and say where its bridge is listened for.
    async fn subscribe(&mut self, symbol: &str, book: bool) -> String {
        self.say(HostToPluginMsg::SubscribeTape {
            symbol: symbol.to_owned(),
            backfill_count: Some(1_000),
        })
        .await;
        if book {
            self.say(HostToPluginMsg::SubscribeBook {
                symbol: symbol.to_owned(),
                depth: None,
            })
            .await;
        }
        let seen = self.until(|m| waiting_on(m).is_some()).await;
        waiting_on(seen.last().expect("one")).expect("an address")
    }
}

fn waiting_on(message: &PluginToHostMsg) -> Option<String> {
    let PluginToHostMsg::Notice {
        headline: Some(headline),
        ..
    } = message
    else {
        return None;
    };
    let addr = headline.strip_prefix("waiting for a MetaTrader bridge on ")?;
    Some(addr.to_owned())
}

fn lost(message: &PluginToHostMsg) -> bool {
    matches!(
        message,
        PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Reconnecting,
            ..
        }
    )
}

async fn bridge(addr: &str, lines: &[String]) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("dial the plugin");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    stream.write_all(text.as_bytes()).await.expect("send");
    stream
}

fn print_of(trade: &Trade) -> Print {
    let buy = trade.side == Side::Buy;
    (trade.timestamp_ms, trade.price, trade.quantity, buy)
}

fn wire_print(trade: &PluginTradeWire) -> Print {
    let buy = trade.side == PluginTradeSide::Buy;
    assert_ne!(trade.side, PluginTradeSide::Unknown);
    (trade.timestamp_ms, trade.price, trade.quantity, buy)
}

fn level(level: &BookLevel) -> (Decimal, Decimal) {
    (level.price(), level.quantity())
}

fn wire_level(level: &PluginBookLevelWire) -> (Decimal, Decimal) {
    (level.price, level.quantity)
}

/// What the built-in decoder makes of `lines`.
async fn built_in(symbol: &str, lines: &[String]) -> (Vec<Print>, Vec<(i64, Book)>) {
    let mut config = ServerConfig::new(symbol);
    config.listen_addr = "127.0.0.1:0".to_owned();
    config.book_capture.enable(1);
    let (tx, mut events) = mpsc::channel(8_192);
    let server = tokio::spawn(run_bridge_server(config, tx));
    let Some(Mt5Event::Status(Mt5Status::Waiting { addr })) = events.recv().await else {
        panic!("the listener did not open");
    };
    let _stream = bridge(&addr, lines).await;
    let (mut prints, mut books) = (Vec::new(), Vec::new());
    loop {
        let event = timeout(WAIT, events.recv()).await.expect("in time");
        match event.expect("listening") {
            Mt5Event::Backfilled(trades) => prints.extend(trades.iter().map(print_of)),
            Mt5Event::Live(trade) => prints.push(print_of(&trade)),
            Mt5Event::Depth(DepthEvent::Snapshot {
                effective_at_ms,
                snapshot,
                ..
            }) => books.push((
                effective_at_ms,
                (
                    snapshot.bids().iter().map(level).collect(),
                    snapshot.asks().iter().map(level).collect(),
                ),
            )),
            Mt5Event::Depth(DepthEvent::Update {
                event_time_ms,
                delta,
                ..
            }) => books.push((
                event_time_ms,
                (
                    delta.bids().iter().map(level).collect(),
                    delta.asks().iter().map(level).collect(),
                ),
            )),
            Mt5Event::Status(Mt5Status::Lost { .. }) => break,
            _ => {}
        }
    }
    server.abort();
    (prints, books)
}

/// What the plugin puts on the wire for the same lines.
async fn plugin(symbol: &str, lines: &[String]) -> (Vec<Print>, Vec<(i64, Book)>) {
    let mut quantick = Quantick::start().await;
    let addr = quantick.subscribe(symbol, true).await;
    let _stream = bridge(&addr, lines).await;
    let (mut prints, mut books) = (Vec::new(), Vec::new());
    let sides = |bids: &[PluginBookLevelWire], asks: &[PluginBookLevelWire]| -> Book {
        (
            bids.iter().map(wire_level).collect(),
            asks.iter().map(wire_level).collect(),
        )
    };
    for message in quantick.until(lost).await {
        match message {
            PluginToHostMsg::TapeBackfill { trades, .. }
            | PluginToHostMsg::TradesBatch { trades, .. } => {
                prints.extend(trades.iter().map(wire_print));
            }
            PluginToHostMsg::BookSnapshot {
                timestamp_ms,
                bids,
                asks,
                ..
            }
            | PluginToHostMsg::BookDelta {
                timestamp_ms,
                bids,
                asks,
                ..
            } => books.push((timestamp_ms, sides(&bids, &asks))),
            _ => {}
        }
    }
    (prints, books)
}

/// A recording as a bridge would send it live: the first `history` ticks as
/// the opening block, then book images, then `bye`.
fn recorded(fixture: &str, history: usize) -> (String, Vec<String>) {
    // The recording's own goodbye goes last, after the book.
    let ticks = fixture.lines().filter(|line| !line.contains(r#""bye""#));
    let mut lines: Vec<String> = ticks.map(str::to_owned).collect();
    let mut hello: serde_json::Value = serde_json::from_str(&lines[0]).expect("hello");
    hello["book_levels"] = 5.into();
    hello["tick_size"] = "5".into();
    let symbol = hello["symbol"].as_str().expect("symbol").to_owned();
    lines[0] = hello.to_string();
    lines.insert(1, r#"{"type":"backfill_start"}"#.to_owned());
    lines.insert(2 + history, r#"{"type":"backfill_end"}"#.to_owned());
    for (seq, bid) in [(1, "3"), (2, "4")] {
        lines.push(format!(
            r#"{{"type":"book","seq":{seq},"time_ms":1784824400000,"bids":[["177795","{bid}"]],"asks":[["177800","5"]]}}"#
        ));
    }
    lines.push(r#"{"type":"bye","reason":"end of recording"}"#.to_owned());
    (symbol, lines)
}

#[tokio::test]
async fn recorded_ticks_give_the_built_in_trades_and_book() {
    for (fixture, history) in [(WIN, 500), (US500, 400)] {
        let (symbol, lines) = recorded(fixture, history);
        let expected = built_in(&symbol, &lines).await;
        let got = plugin(&symbol, &lines).await;
        assert!(expected.0.len() > 500, "{symbol}: {}", expected.0.len());
        assert!(!expected.1.is_empty(), "{symbol}: no book");
        assert_eq!(got.0.len(), expected.0.len(), "{symbol}: prints");
        assert_eq!(got, expected, "{symbol}");
    }
}

fn hello() -> String {
    r#"{"type":"hello","schema":1,"bridge":"fake","bridge_version":"0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":0,"book_levels":5,"tick_size":"5","history_paging":true}"#
        .to_owned()
}

fn tick(seq: u64, time_ms: i64, last: u32) -> String {
    format!(
        r#"{{"type":"tick","seq":{seq},"time_ms":{time_ms},"bid":"0","ask":"0","last":"{last}","volume":1,"flags":1080}}"#
    )
}

fn block(kind: &str, ticks: Vec<String>) -> Vec<String> {
    let mut lines = vec![format!(r#"{{"type":"{kind}_start"}}"#)];
    lines.extend(ticks);
    lines.push(format!(r#"{{"type":"{kind}_end"}}"#));
    lines
}

#[tokio::test]
async fn a_dropped_bridge_reconnects_and_its_history_is_recovered_not_replayed_as_live() {
    let mut quantick = Quantick::start().await;
    let addr = quantick.subscribe("WIN$N", true).await;

    let mut first = vec![hello()];
    first.extend(block(
        "backfill",
        vec![tick(1, 1_000, 100), tick(2, 1_001, 105)],
    ));
    first.push(tick(3, 2_000, 110));
    first.push(
        r#"{"type":"book","seq":1,"time_ms":2000,"bids":[["105","3"]],"asks":[["110","5"]]}"#
            .to_owned(),
    );
    let stream = bridge(&addr, &first).await;
    let seen = quantick
        .until(|m| matches!(m, PluginToHostMsg::BookSnapshot { .. }))
        .await;
    assert!(seen.iter().any(|m| matches!(
        m,
        PluginToHostMsg::QuoteReference { tick_size: Some(tick), .. } if *tick == Decimal::from(5)
    )));

    drop(stream);
    let seen = quantick.until(lost).await;
    assert!(
        seen.iter()
            .any(|m| matches!(m, PluginToHostMsg::BookDown { .. })),
        "{seen:?}"
    );

    let mut second = vec![hello()];
    second.extend(block(
        "backfill",
        vec![
            // The tick rule gives a block's first tick no side, so it is not a print.
            tick(1, 1_001, 105),
            tick(2, 2_000, 110),
            tick(3, 3_000, 115),
            tick(4, 4_000, 120),
        ],
    ));
    second.push(tick(5, 5_000, 125));
    let mut stream = bridge(&addr, &second).await;
    let seen = quantick
        .until(|m| matches!(m, PluginToHostMsg::TradesBatch { .. }))
        .await;
    let mut counts = BTreeMap::new();
    for message in &seen {
        match message {
            PluginToHostMsg::RecoveredTrades { trades, .. } => {
                let times: Vec<i64> = trades.iter().map(|t| t.timestamp_ms).collect();
                assert_eq!(times, [3_000, 4_000]);
                *counts.entry("recovered").or_insert(0) += 1;
            }
            PluginToHostMsg::TapeGap { .. } => panic!("the block overlaps: no hole"),
            PluginToHostMsg::TradesBatch { trades, .. } => {
                let times: Vec<i64> = trades.iter().map(|t| t.timestamp_ms).collect();
                assert_eq!(times, [5_000]);
            }
            PluginToHostMsg::TapeBackfill { .. } => panic!("a second backfill"),
            _ => {}
        }
    }
    assert_eq!(counts.get("recovered"), Some(&1), "{seen:?}");

    // A page the chart asks for reaches the bridge and comes back.
    quantick
        .say(HostToPluginMsg::LoadOlder {
            request_id: 7,
            symbol: "WIN$N".to_owned(),
            before_ms: 1_000,
            count: 50_000,
        })
        .await;
    let mut asked = String::new();
    let (read, mut write) = stream.split();
    timeout(WAIT, BufReader::new(read).read_line(&mut asked))
        .await
        .expect("in time")
        .expect("read");
    assert_eq!(
        asked.trim(),
        r#"{"type":"load_older","count":20000,"before_ms":1000}"#
    );
    let page = block("history", vec![tick(5, 500, 95), tick(6, 600, 100)]);
    let text: String = page.iter().map(|line| format!("{line}\n")).collect();
    write.write_all(text.as_bytes()).await.expect("send");
    let seen = quantick
        .until(|m| matches!(m, PluginToHostMsg::HistoryPrepended { .. }))
        .await;
    assert!(matches!(
        seen.last(),
        Some(PluginToHostMsg::HistoryPrepended { request_id: 7, trades, .. }) if !trades.is_empty()
    ));

    quantick.say(HostToPluginMsg::Ping { seq: 9 }).await;
    quantick
        .until(|m| matches!(m, PluginToHostMsg::Pong { seq: 9 }))
        .await;
}

/// A day reference as `(price, first millisecond, first it no longer holds)`.
type Reference = (Decimal, i64, i64);

fn settlement(time_ms: i64, price: &str) -> String {
    format!(r#"{{"type":"settlement","price":"{price}","time_ms":{time_ms}}}"#)
}

/// A bridge session of a broker `offset_s` from UTC that says `readings`.
fn settling(offset_s: i64, readings: &[(i64, &str)]) -> Vec<String> {
    let clock = format!(r#""server_utc_offset_s":{offset_s}"#);
    let mut lines = vec![hello().replace(r#""server_utc_offset_s":0"#, &clock)];
    lines.extend(readings.iter().map(|&(at, price)| settlement(at, price)));
    lines.push(r#"{"type":"bye","reason":"end"}"#.to_owned());
    lines
}

/// The references the built-in feed gives a tab for `lines`: it passes each
/// settlement the decoder windows on unchanged.
async fn built_in_references(lines: &[String]) -> Vec<Reference> {
    let mut config = ServerConfig::new("WIN$N");
    config.listen_addr = "127.0.0.1:0".to_owned();
    let (tx, mut events) = mpsc::channel(64);
    let server = tokio::spawn(run_bridge_server(config, tx));
    let Some(Mt5Event::Status(Mt5Status::Waiting { addr })) = events.recv().await else {
        panic!("the listener did not open");
    };
    let _stream = bridge(&addr, lines).await;
    let mut references = Vec::new();
    loop {
        let event = timeout(WAIT, events.recv()).await.expect("in time");
        match event.expect("listening") {
            Mt5Event::Settlement(Some(day)) => {
                references.push((day.price, day.from_ms, day.until_ms));
            }
            Mt5Event::Status(Mt5Status::Lost { .. }) => break,
            _ => {}
        }
    }
    server.abort();
    references
}

fn references(frames: &[PluginToHostMsg]) -> Vec<Reference> {
    (frames.iter())
        .filter_map(|frame| match *frame {
            PluginToHostMsg::QuoteReference {
                prev_close: Some(price),
                timestamp_ms,
                valid_from_ms: Some(from),
                valid_until_ms: Some(until),
                ..
            } => {
                assert_eq!(timestamp_ms, from);
                Some((price, from, until))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_settlement_holds_over_the_built_in_window() {
    // 2026-07-23, server time.
    const DAY: i64 = 1_784_764_800_000;
    const HOUR: i64 = 3_600_000;
    for offset_s in [0, -10_800, 10_800] {
        let mut quantick = Quantick::start().await;
        let addr = quantick.subscribe("WIN$N", false).await;
        // A reading in the session, then the one published after its close;
        // then a bridge that reconnects in the evening.
        let sessions = [
            settling(
                offset_s,
                &[(DAY + 10 * HOUR, "130000"), (DAY + 19 * HOUR, "131000")],
            ),
            settling(offset_s, &[(DAY + 20 * HOUR, "131000")]),
        ];
        for (session, lines) in sessions.iter().enumerate() {
            let what = format!("offset {offset_s}, session {session}");
            let expected = built_in_references(lines).await;
            assert_eq!(expected.len(), 2 - session, "{what}");
            let _stream = bridge(&addr, lines).await;
            let seen = quantick.until(lost).await;
            assert_eq!(references(&seen), expected, "{what}");
        }
    }
}
