//! Tests for [`crate::plugin`].

use std::time::Duration;

use quantick_feed_plugin::{
    HostToPluginMsg, PluginCapabilitiesWire, PluginNoticeLevel, PluginSessionHub, PluginToHostMsg,
    PluginTradeSide, PluginTradeWire, connect_accepted_stream, generate_secret_hex,
};
use quantick_sources::plugin::PluginFeed;
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::*;

#[path = "../../feed-plugin/tests/support/hello.rs"]
mod hello;

#[test]
fn spawn_unconfigured_emits_honest_attention_and_conservative_capabilities() {
    let mut handle = spawn_unconfigured("cedro-crystal", "WINFUT");
    let notice = handle.notices.try_recv().expect("attention notice queued");
    assert!(matches!(
        notice,
        FeedNotice::Attention { headline, .. }
            if headline.contains("cedro-crystal") && headline.contains("WINFUT")
    ));
    let caps = *handle.capabilities.borrow();
    assert!(caps.transport);
    assert!(!caps.book_capture);
    assert!(!caps.order_routing);
}

/// *Load older* asks for prints older than the chart holds, also when the chart
/// was kept across a reconnect and this session opened elsewhere.
#[test]
fn a_kept_chart_starts_where_it_did_until_a_page_reaches_back() {
    let prints = |times: &[i64]| -> Vec<quantick_engine::Trade> {
        times
            .iter()
            .map(|&timestamp_ms| quantick_engine::Trade {
                agg_id: 1,
                timestamp_ms,
                price: Decimal::ONE,
                quantity: Decimal::ONE,
                side: quantick_engine::Side::Buy,
            })
            .collect()
    };
    for (case, kept, opening_starts, after_opening) in [
        ("new chart", false, 300, 300),
        ("opening newer than the kept chart", true, 300, 200),
        ("opening older than the kept chart", true, 100, 200),
    ] {
        let mut start = ChartStart::default();
        if kept {
            start.resume(&ResumeSeam {
                last_ms: 900,
                held_at_last: 1,
                last_id: Some(1),
                oldest_ms: 200,
                oldest_id: Some(1),
            });
        }
        start.hear(&FeedEvent::Backfilled(prints(&[opening_starts, 950])));
        assert_eq!(start.ms, Some(after_opening), "{case}");
        start.hear(&FeedEvent::HistoryPrepended(prints(&[50, 60])));
        assert_eq!(start.ms, Some(50), "{case}");
    }
}

#[tokio::test]
async fn spawn_with_hub_multiplexes_two_feed_handles_over_one_plugin_session() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("secret");
    let secret_clone = secret.clone();

    let peer_task = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);

        let hello = hello::hello(
            "cedro-crystal",
            secret_clone,
            PluginCapabilitiesWire {
                traded_volume: true,
                book_capture: true,
                ..PluginCapabilitiesWire::default()
            },
        );
        let mut line = serde_json::to_string(&hello).expect("encode hello");
        line.push('\n');
        w.write_all(line.as_bytes()).await.expect("write hello");
        w.flush().await.expect("flush hello");

        let mut incoming = String::new();
        reader.read_line(&mut incoming).await.expect("read sub");
        let first_cmd: HostToPluginMsg =
            serde_json::from_str(incoming.trim()).expect("parse subscribe");
        assert!(matches!(
            first_cmd,
            HostToPluginMsg::SubscribeTape { ref symbol, .. } if symbol == "WINFUT"
        ));

        let trade_msg = PluginToHostMsg::Trade {
            symbol: "WINFUT".to_string(),
            trade: PluginTradeWire {
                timestamp_ms: 1_700_000_010_000,
                price: Decimal::new(131_600, 0),
                quantity: Decimal::new(5, 0),
                side: PluginTradeSide::Sell,
                trade_id: None,
                deal_count: None,
            },
        };
        let mut line = serde_json::to_string(&trade_msg).expect("encode trade");
        line.push('\n');
        w.write_all(line.as_bytes()).await.expect("write trade");

        let notice_msg = PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Connected,
            symbol: None,
            headline: None,
            next_step: None,
            unlisted: None,
        };
        let mut line = serde_json::to_string(&notice_msg).expect("encode notice");
        line.push('\n');
        w.write_all(line.as_bytes()).await.expect("write notice");
        w.flush().await.expect("flush");

        // Expect UnsubscribeTape + Shutdown when both FeedHandles drop.
        incoming.clear();
        reader.read_line(&mut incoming).await.expect("read unsub");
        let unsub: HostToPluginMsg = serde_json::from_str(incoming.trim()).expect("parse unsub");
        assert_eq!(
            unsub,
            HostToPluginMsg::UnsubscribeTape {
                symbol: "WINFUT".to_string()
            }
        );

        incoming.clear();
        reader
            .read_line(&mut incoming)
            .await
            .expect("read shutdown");
        let shutdown: HostToPluginMsg =
            serde_json::from_str(incoming.trim()).expect("parse shutdown");
        assert_eq!(shutdown, HostToPluginMsg::Shutdown);
    });

    let (stream, _) = listener.accept().await.expect("accept");
    let (hello, transport) =
        connect_accepted_stream(stream, "cedro-crystal", &secret, Duration::from_secs(3))
            .await
            .expect("handshake");
    let hub = PluginSessionHub::from_transport(hello, transport, None);

    let mut handle1 = spawn_with_hub("WINFUT", &hub);
    let mut handle2 = spawn_with_hub("WINFUT", &hub);

    for (idx, h) in [(1, &mut handle1), (2, &mut handle2)] {
        let ev = timeout(Duration::from_secs(2), h.events.recv())
            .await
            .expect("recv trade")
            .expect("open");
        assert!(
            matches!(ev, FeedEvent::Live(t) if t.price == Decimal::new(131_600, 0)),
            "handle {idx} should receive live trade"
        );
        let notice = timeout(Duration::from_secs(2), h.notices.recv())
            .await
            .expect("recv notice")
            .expect("open");
        assert_eq!(notice, FeedNotice::Connected, "handle {idx} notice");
    }

    drop(handle1);
    drop(handle2);
    timeout(Duration::from_secs(3), peer_task)
        .await
        .expect("peer finishes cleanly")
        .expect("peer task ok");
}

#[test]
fn configure_installed_plugins_and_start_by_id() {
    let start = |id: &str| crate::spawn_for_feed(id, "WINFUT", &Default::default(), None);
    let manifest: PluginManifest = serde_json::from_value(serde_json::json!({
        "schema": 1, "id": "cedro-test-unlaunchable", "name": "Cedro Test", "short_name": "CT",
        "chip": "C", "version": "0.1.0", "description": "Test manifest",
        "capabilities": ["market_data"], "command": ["nonexistent-quantick-plugin-binary-xyz"],
        "single_connection": true, "default_symbols": ["WINFUT"],
    }))
    .expect("the test manifest parses");

    // A listed feed answers to its own id, served by the plugin that lists it.
    let pair = PluginManifest {
        id: "pair".to_owned(),
        feeds: ["pair", "binance-futures"]
            .map(|id| PluginFeed {
                id: id.to_owned(),
                name: id.to_owned(),
                ..PluginFeed::default()
            })
            .to_vec(),
        ..manifest.clone()
    };
    configure_installed_plugins([(pair, PathBuf::from("."))]);
    for id in ["pair", "binance-futures"] {
        let found = installed(id).map(|(one, _)| one.id);
        assert_eq!(found.as_deref(), Some("pair"), "{id}");
    }
    let mut listed = start("binance-futures");
    let notice = listed.notices.try_recv().expect("working notice");
    assert!(matches!(notice, FeedNotice::Working { .. }), "{notice:?}");

    // One plugin under a built-in provider's id: the installed one starts.
    let shadow = PluginManifest {
        id: "hyperliquid".to_owned(),
        ..manifest.clone()
    };
    configure_installed_plugins([manifest, shadow].map(|one| (one, PathBuf::from("."))));
    let mut shadowed = start("hyperliquid");
    let notice = shadowed.notices.try_recv().expect("working notice");
    assert!(matches!(notice, FeedNotice::Working { .. }), "{notice:?}");

    // An id that is neither installed nor built in says so.
    let mut missing = start("not-installed-plugin");
    let notice = missing.notices.try_recv().expect("unconfigured notice");
    assert!(matches!(
        notice,
        FeedNotice::Attention { headline, .. }
            if headline.contains("not-installed-plugin") && headline.contains("WINFUT")
    ));

    // Registered plugin queues a starting Working notice (rather than unconfigured Attention).
    let mut registered = start("cedro-test-unlaunchable");
    let start_notice = registered
        .notices
        .try_recv()
        .expect("starting working notice");
    assert!(matches!(
        start_notice,
        FeedNotice::Working { headline } if headline.contains("Cedro Test")
    ));

    // Clean up global table for other tests.
    configure_installed_plugins(std::iter::empty());
}
