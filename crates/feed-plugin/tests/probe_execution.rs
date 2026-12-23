//! Temporary probe: execution messages on a market-data session. Not for merging.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use quantick_feed_plugin::{
    PluginNotice, PluginSessionHub, SubscriberCommand, connect_accepted_stream,
};
use quantick_sources::feed_event::FeedEvent;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

const SPEC: &str = include_str!("../../../docs/plugins/PROTOCOL.md");
const WAIT: Duration = Duration::from_secs(20);

const HELLO: &str = r#"{"type":"hello","protocol":1,"plugin_id":"probe","version":"1","secret":"s","capabilities":{"book_capture":true,"traded_volume":true}}"#;
const HELLO_WITH_EXECUTION: &str = r#"{"type":"hello","protocol":1,"plugin_id":"probe","version":"1","secret":"s","capabilities":{"book_capture":true,"traded_volume":true},"execution":{"version":1,"venue":"V","stops":"limit","linked_exits":true,"flatten_cancels":"all"}}"#;

/// A plain market-data session on `WINZ26`, the symbol the documented
/// execution examples also name.
const MARKET: &[&str] = &[
    r#"{"type":"notice","level":"connected"}"#,
    r#"{"type":"symbol_capabilities","symbol":"WINZ26","capabilities":{"book_capture":true,"traded_volume":true,"ohlcv_history":true}}"#,
    r#"{"type":"quote_reference","symbol":"WINZ26","timestamp_ms":1798000000000,"prev_close":"167000","last":"168000","tick_size":"5"}"#,
    r#"{"type":"tape_backfill","symbol":"WINZ26","trades":[{"timestamp_ms":1000,"price":"168000","quantity":"1","side":"buy","deal_count":2},{"timestamp_ms":1001,"price":"168005","quantity":"2"}],"complete":true}"#,
    r#"{"type":"tape_gap","symbol":"WINZ26","from_ms":1001,"to_ms":2000}"#,
    r#"{"type":"book_snapshot","symbol":"WINZ26","timestamp_ms":2000,"bids":[{"price":"168000","quantity":"3"}],"asks":[{"price":"168010","quantity":"4"}]}"#,
    r#"{"type":"trade","symbol":"WINZ26","trade":{"timestamp_ms":2001,"price":"168000","quantity":"1"}}"#,
    r#"{"type":"trades_batch","symbol":"WINZ26","trades":[{"timestamp_ms":3002,"price":"168000","quantity":"1","deal_count":5},{"timestamp_ms":4003,"price":"167995","quantity":"7","side":"unknown"}]}"#,
    r#"{"type":"book_delta","symbol":"WINZ26","timestamp_ms":2002,"bids":[{"price":"168000","quantity":"0"}],"asks":[{"price":"777","quantity":"4"}]}"#,
    r#"{"type":"trade","symbol":"WINZ26","trade":{"timestamp_ms":5000,"price":"999","quantity":"1"}}"#,
];

/// Every documented line only an execution plugin sends.
fn execution_lines() -> Vec<String> {
    let kinds = [
        "exec_account",
        "exec_link",
        "exec_status",
        "order_report",
        "position_report",
        "request_result",
        "exec_snapshot",
    ];
    let lines: Vec<String> = SPEC
        .lines()
        .filter(|line| {
            kinds
                .iter()
                .any(|kind| line.starts_with(&format!("{{\"type\":\"{kind}\"")))
        })
        .map(str::to_owned)
        .collect();
    for kind in kinds {
        assert!(lines.iter().any(|line| line.contains(kind)), "no {kind}");
    }
    lines
}

fn describe(event: &FeedEvent) -> String {
    match event {
        FeedEvent::Backfilled(trades) => format!("backfilled {trades:?}"),
        FeedEvent::Live(trade) => format!("live {trade:?}"),
        FeedEvent::LiveBatch(trades) => format!("batch {trades:?}"),
        FeedEvent::DealCounter(sample) => format!("deals {sample:?}"),
        FeedEvent::PriceDecimals(decimals) => format!("decimals {decimals}"),
        FeedEvent::DayReference(reference) => format!("day {reference:?}"),
        FeedEvent::Continuity(continuity) => format!("gap {continuity:?}"),
        _ => "another event".to_owned(),
    }
}

#[derive(Debug, PartialEq)]
struct Seen {
    events: Vec<String>,
    book: Vec<String>,
    notices: Vec<PluginNotice>,
    capabilities: String,
    /// The `type` of every line the plugin side received.
    to_plugin: Vec<String>,
    closed: bool,
}

/// Run one session in which the fake plugin sends `hello` and then `script`.
async fn session(hello: &'static str, script: Vec<String>) -> Seen {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let peer = tokio::spawn(async move {
        let (read, mut write) = TcpStream::connect(address).await.unwrap().into_split();
        write
            .write_all(format!("{hello}\n").as_bytes())
            .await
            .unwrap();
        let mut lines = BufReader::new(read).lines();
        let mut received = Vec::new();
        let kind = |line: String| {
            let value: Value = serde_json::from_str(&line).unwrap();
            value["type"].as_str().unwrap().to_owned()
        };
        while received.last().map(String::as_str) != Some("subscribe_book") {
            let line = lines.next_line().await.unwrap().unwrap();
            received.push(kind(line));
        }
        for line in script {
            // The host may hang up on a line it refuses.
            if write
                .write_all(format!("{line}\n").as_bytes())
                .await
                .is_err()
            {
                break;
            }
        }
        while let Ok(Some(line)) = lines.next_line().await {
            received.push(kind(line));
        }
        received
    });
    let (stream, _) = listener.accept().await.unwrap();
    let (hello, transport) = connect_accepted_stream(stream, "probe", "s", WAIT)
        .await
        .unwrap();
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    let mut tab = hub.subscribe("WINZ26", Some(10)).unwrap();
    tab.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        })
        .await
        .unwrap();

    let mut events = Vec::new();
    loop {
        match timeout(WAIT, tab.events.recv()).await.unwrap() {
            Some(event) => {
                events.push(describe(&event));
                if events.last().unwrap().contains("price: 999") {
                    break;
                }
            }
            None => break,
        }
    }
    // Whatever trails the last market line has this long to do harm.
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Ok(event) = tab.events.try_recv() {
        events.push(describe(&event));
    }
    let mut book = Vec::new();
    while let Ok(event) = tab.book_events.try_recv() {
        book.push(format!("{event:?}"));
    }
    let mut notices = Vec::new();
    while let Ok(notice) = tab.notices.try_recv() {
        notices.push(notice);
    }
    let capabilities = format!("{:?}", *tab.capabilities.borrow());
    let closed = hub.is_closed();
    drop(tab);
    let to_plugin = timeout(WAIT, peer).await.unwrap().unwrap();
    Seen {
        events,
        book,
        notices,
        capabilities,
        to_plugin,
        closed,
    }
}

fn plain() -> Vec<String> {
    MARKET.iter().map(|line| (*line).to_owned()).collect()
}

/// Every execution line before, between and after the market lines.
fn salted() -> Vec<String> {
    let execution = execution_lines();
    let mut script = execution.clone();
    for line in MARKET {
        script.push((*line).to_owned());
        script.extend(execution.iter().cloned());
    }
    script
}

#[tokio::test]
async fn execution_messages_neither_end_nor_change_a_market_data_session() {
    let baseline = session(HELLO, plain()).await;
    assert!(!baseline.closed);
    assert_eq!(baseline.notices, [PluginNotice::Connected]);
    assert!(baseline.events.len() >= 7, "{:?}", baseline.events);
    assert!(!baseline.events.contains(&"another event".to_owned()));
    assert!(baseline.book.iter().any(|event| event.contains("777")));
    assert_eq!(session(HELLO, salted()).await, baseline);
}

#[tokio::test]
async fn an_execution_hello_leaves_a_market_data_session_as_it_was() {
    let baseline = session(HELLO, plain()).await;
    assert_eq!(session(HELLO_WITH_EXECUTION, plain()).await, baseline);
    assert_eq!(session(HELLO_WITH_EXECUTION, salted()).await, baseline);
    let orders = ["exec_", "order_", "protect_", "flatten"];
    for kind in &baseline.to_plugin {
        assert!(
            !orders.iter().any(|order| kind.starts_with(order)),
            "{kind}"
        );
    }
}

/// Current behaviour: a line that is not a valid message ends the session, and
/// an execution message with a numeric quantity is such a line.
#[tokio::test]
async fn observed_a_malformed_execution_message_ends_a_market_data_session() {
    let mut script =
        vec![r#"{"type":"position_report","symbol":"WINZ26","net":2,"inferred":false}"#.to_owned()];
    script.extend(plain());
    let seen = session(HELLO, script).await;
    assert!(seen.closed);
    assert!(seen.events.is_empty(), "{:?}", seen.events);
    assert!(matches!(
        seen.notices.as_slice(),
        [PluginNotice::Reconnecting { .. }]
    ));
}
