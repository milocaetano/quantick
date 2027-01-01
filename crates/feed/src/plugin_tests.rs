//! Tests for [`crate::plugin`].

use std::time::Duration;

use quantick_plugin_host::{
    HostToPluginMsg, PluginCandleWire, PluginCapabilitiesWire, PluginNoticeLevel, PluginSessionHub,
    PluginToHostMsg, PluginTradeSide, PluginTradeWire, connect_accepted_stream,
    generate_secret_hex,
};
use quantick_sources::plugin::PluginFeed;
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::*;

#[path = "../../plugin-host/tests/support/hello.rs"]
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
        id: "binance".to_owned(),
        ..manifest.clone()
    };
    configure_installed_plugins([manifest, shadow].map(|one| (one, PathBuf::from("."))));
    let mut shadowed = start("binance");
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

/// A kept chart whose new session does not reach back to the held print has a
/// hole, however short; an automatic reconnect makes short ones common.
#[test]
fn a_session_that_opens_past_the_held_print_marks_the_hole() {
    let print_at = |timestamp_ms: i64| quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    let prints = |at: &[i64]| -> Vec<_> { at.iter().map(|&ms| print_at(ms)).collect() };
    for (case, first, marked) in [
        (
            "reaches",
            FeedEvent::Backfilled(prints(&[9_000, 11_000])),
            false,
        ),
        ("opens late", FeedEvent::Backfilled(prints(&[12_000])), true),
        ("live only", FeedEvent::Live(print_at(12_000)), true),
    ] {
        let mut start = ChartStart::default();
        start.resume(&ResumeSeam {
            last_ms: 10_000,
            held_at_last: 1,
            last_id: None,
            oldest_ms: 200,
            oldest_id: None,
        });
        assert!(
            start
                .unverified(&FeedEvent::Backfilled(Vec::new()))
                .is_none()
        );
        let hole = start.unverified(&first);
        assert_eq!(hole.is_some(), marked, "{case}");
        assert!(start.unverified(&first).is_none(), "{case}: judged once");
    }
}

/// Through a plugin that sends live prints only: the seam is heard before the
/// first of them, and the hole goes to the chart ahead of it.
#[tokio::test]
async fn a_resumed_plugin_with_live_prints_only_sends_the_hole_first() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("secret");
    let secret_clone = secret.clone();
    let peer = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        let capabilities = PluginCapabilitiesWire::default();
        let hello = hello::hello("venue", secret_clone, capabilities);
        let mut line = serde_json::to_string(&hello).expect("encode hello");
        line.push('\n');
        w.write_all(line.as_bytes()).await.expect("write hello");
        let mut incoming = String::new();
        reader.read_line(&mut incoming).await.expect("read sub");
        let trade = PluginToHostMsg::Trade {
            symbol: "BTC".to_string(),
            trade: PluginTradeWire {
                timestamp_ms: 12_000,
                price: Decimal::ONE,
                quantity: Decimal::ONE,
                side: PluginTradeSide::Buy,
                trade_id: None,
                deal_count: None,
            },
        };
        let mut line = serde_json::to_string(&trade).expect("encode trade");
        line.push('\n');
        w.write_all(line.as_bytes()).await.expect("write trade");
        // Held open until the host closes.
        while reader.read_line(&mut incoming).await.is_ok_and(|n| n > 0) {}
    });

    let (stream, _) = listener.accept().await.expect("accept");
    let wait = Duration::from_secs(3);
    let (hello, transport) = connect_accepted_stream(stream, "venue", &secret, wait)
        .await
        .expect("handshake");
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    let mut handle = spawn_with_hub("BTC", &hub);
    let seam = ResumeSeam {
        last_ms: 10_000,
        held_at_last: 1,
        last_id: None,
        oldest_ms: 200,
        oldest_id: None,
    };
    let resume = FeedCommand::ResumeAfter(seam);
    handle.commands.send(resume).await.expect("resume");

    let mut next = async || {
        let event = timeout(Duration::from_secs(2), handle.events.recv()).await;
        event.expect("an event").expect("open")
    };
    let hole = next().await;
    let marked = matches!(&hole, FeedEvent::Continuity(mark) if mark.gap.is_some_and(
        |gap| (gap.from_ms, gap.to_ms) == (10_000, 12_000)
    ));
    assert!(marked);
    assert!(matches!(next().await, FeedEvent::Live(_)));
    peer.abort();
}

/// The one-shot daily candles: no tape is subscribed for them, and the newest
/// slice the plugin sends first ends up last.
#[tokio::test]
async fn candles_are_asked_for_with_no_tape_and_come_back_oldest_first() {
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
        let hello = hello::hello("rates", secret_clone, PluginCapabilitiesWire::default());
        let line = serde_json::to_string(&hello).expect("encode hello") + "\n";
        w.write_all(line.as_bytes()).await.expect("write hello");

        let mut incoming = String::new();
        reader.read_line(&mut incoming).await.expect("read request");
        let asked: HostToPluginMsg = serde_json::from_str(incoming.trim()).expect("parse");
        let HostToPluginMsg::FetchOhlcv {
            request_id,
            symbol,
            interval_ms,
            span_ms: 20,
            before_ms: None,
        } = asked
        else {
            panic!("a candle request comes first, with no subscribe_tape: {asked:?}");
        };
        for (open_time, is_last) in [(10, false), (0, true)] {
            let slice = PluginToHostMsg::OhlcvHistory {
                request_id,
                symbol: symbol.clone(),
                interval_ms,
                candles: vec![PluginCandleWire {
                    open_time_ms: open_time,
                    close_time_ms: open_time + 9,
                    open: Decimal::ONE,
                    high: Decimal::ONE,
                    low: Decimal::ONE,
                    close: Decimal::ONE,
                    volume: Decimal::ONE,
                    buy_volume: None,
                    sell_volume: None,
                    trade_count: None,
                }],
                is_last,
                incomplete: is_last,
            };
            let line = serde_json::to_string(&slice).expect("encode slice") + "\n";
            w.write_all(line.as_bytes()).await.expect("write slice");
        }
        incoming.clear();
        reader.read_line(&mut incoming).await.expect("read end");
        let end: HostToPluginMsg = serde_json::from_str(incoming.trim()).expect("parse");
        assert_eq!(end, HostToPluginMsg::Shutdown, "no tape to unsubscribe");
    });

    let (stream, _) = listener.accept().await.expect("accept");
    let (hello, transport) =
        connect_accepted_stream(stream, "rates", &secret, Duration::from_secs(3))
            .await
            .expect("handshake");
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    let subscription = hub.subscribe_candles("USDTBRL").expect("subscribe");

    let (bars, complete) = ask_candles(subscription, 10, 20).await.expect("answered");

    assert_eq!(
        bars.iter().map(|b| b.open_time).collect::<Vec<_>>(),
        [0, 10]
    );
    assert!(!complete, "the plugin said the run came short");
    timeout(Duration::from_secs(3), peer_task)
        .await
        .expect("peer finishes")
        .expect("peer ok");
}

/// What a chart that ended at `held_ms` gets from a session that sends
/// `frames`: the prints it keeps and the stretches it marks.
async fn resumed(held_ms: i64, frames: &[serde_json::Value]) -> (Vec<i64>, Vec<(i64, i64)>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("local addr").port();
    let lines: String = frames.iter().map(|frame| format!("{frame}\n")).collect();
    tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        let hello = hello::hello(
            "venue",
            "secret".to_owned(),
            PluginCapabilitiesWire::default(),
        );
        let hello = serde_json::to_string(&hello).expect("encode hello") + "\n";
        w.write_all(hello.as_bytes()).await.expect("write hello");
        let mut incoming = String::new();
        reader.read_line(&mut incoming).await.expect("read sub");
        w.write_all(lines.as_bytes()).await.expect("write frames");
        while reader.read_line(&mut incoming).await.is_ok_and(|n| n > 0) {}
    });
    let (stream, _) = listener.accept().await.expect("accept");
    let wait = Duration::from_secs(3);
    let (hello, transport) = connect_accepted_stream(stream, "venue", "secret", wait)
        .await
        .expect("handshake");
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    let mut handle = spawn_with_hub("BTC", &hub);
    let seam = ResumeSeam {
        last_ms: held_ms,
        held_at_last: 1,
        last_id: None,
        oldest_ms: held_ms - 60_000,
        oldest_id: None,
    };
    let resume = FeedCommand::ResumeAfter(seam);
    assert!(handle.commands.send(resume).await.is_ok(), "told");
    let mut seams = quantick_sources::seams::TimelineSeams::default();
    seams.arm(Some(held_ms));
    let mut kept = Vec::new();
    while let Ok(Some(event)) = timeout(Duration::from_secs(1), handle.events.recv()).await {
        let trades = match &event {
            FeedEvent::Backfilled(trades) | FeedEvent::LiveBatch(trades) => trades.as_slice(),
            FeedEvent::Live(trade) => std::slice::from_ref(trade),
            FeedEvent::Continuity(continuity) => {
                if let Some(gap) = continuity.gap {
                    seams.retain(gap, "test", "test");
                }
                continue;
            }
            _ => continue,
        };
        let fresh = if seams.armed() {
            seams.resume(trades, "test", "test")
        } else {
            trades
        };
        kept.extend(fresh.iter().map(|trade| trade.timestamp_ms));
    }
    let marked = seams.gaps().iter().map(|g| (g.from_ms, g.to_ms)).collect();
    (kept, marked)
}

/// A chart kept through a reconnect: what was traded while the feed was away is
/// on the chart or marked, however short.
#[tokio::test]
async fn what_a_kept_chart_missed_is_on_it_or_marked() {
    let print = |ms: i64| {
        serde_json::json!({"timestamp_ms": ms, "price": "1",
        "quantity": "1", "side": "buy"})
    };
    let backfill = |at: &[i64]| {
        let trades: Vec<_> = at.iter().map(|&ms| print(ms)).collect();
        serde_json::json!({"type": "tape_backfill", "symbol": "BTC", "trades": trades,
            "complete": true})
    };
    let live = |ms| serde_json::json!({"type": "trade", "symbol": "BTC", "trade": print(ms)});
    let tape = [
        backfill(&[100_000, 101_000, 102_000]),
        live(105_000),
        serde_json::json!({"type": "tape_gap", "symbol": "BTC", "from_ms": 105_000,
            "to_ms": 109_000, "missing_messages": 3, "non_monotonic": false}),
        live(109_000),
    ];
    let hole = (105_000, 109_000);
    // The opening reaches the held print, ends long after it, or just after.
    for (held, marked) in [
        (101_000, vec![hole]),
        (92_000, vec![(92_000, 100_000), hole]),
        (99_000, vec![(99_000, 100_000), hole]),
    ] {
        assert_eq!(resumed(held, &tape).await.1, marked, "held {held}");
    }
    let kept = resumed(101_000, &tape).await.0;
    assert_eq!(kept, [102_000, 105_000, 109_000]);
    // The opening read failed: an empty backfill, then live prints.
    let failed = [backfill(&[]), live(100_000)];
    let expected = (vec![100_000], vec![(99_000, 100_000)]);
    assert_eq!(resumed(99_000, &failed).await, expected);
}

/// A chart opened while [`end_unused`] ends a process that only a search left
/// must not be handed the ending session.
#[tokio::test]
async fn a_chart_opened_while_an_unused_session_ends_starts_a_fresh_one() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("secret");
    let secret_clone = secret.clone();
    let (ending_tx, ending) = tokio::sync::oneshot::channel();

    let peer_task = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (r, mut w) = stream.into_split();
        let hello = hello::hello("searched", secret_clone, PluginCapabilitiesWire::default());
        let line = serde_json::to_string(&hello).expect("encode hello") + "\n";
        w.write_all(line.as_bytes()).await.expect("write hello");

        let mut incoming = String::new();
        BufReader::new(r)
            .read_line(&mut incoming)
            .await
            .expect("read end");
        let end: HostToPluginMsg = serde_json::from_str(incoming.trim()).expect("parse");
        assert_eq!(end, HostToPluginMsg::Shutdown);
        ending_tx.send(()).expect("test waits");
    });

    let (stream, _) = listener.accept().await.expect("accept");
    let (hello, transport) =
        connect_accepted_stream(stream, "searched", &secret, Duration::from_secs(3))
            .await
            .expect("handshake");
    let slot = hub_slot_for("searched");
    *slot.lock().await = Some(PluginSessionHub::from_transport(hello, transport, None));

    end_unused(|| false);
    timeout(Duration::from_secs(3), ending)
        .await
        .expect("the unused session is ended")
        .expect("peer task ok");

    // A command that cannot start: the error shows a fresh start was tried.
    let manifest: PluginManifest = serde_json::from_value(serde_json::json!({
        "schema": 1, "id": "searched", "name": "Searched", "short_name": "S",
        "chip": "S", "version": "0.1.0", "description": "Test manifest",
        "capabilities": ["market_data"], "command": ["nonexistent-quantick-plugin-binary-xyz"],
        "default_symbols": ["WINFUT"],
    }))
    .expect("the test manifest parses");
    let subscribe = |hub: &PluginSessionHub| hub.subscribe("WINFUT", None);
    let failed = attach(&slot, &manifest, Path::new("."), subscribe)
        .await
        .map_err(|(failed, _)| failed);
    assert_eq!(failed.err(), Some("failed to start"));
    assert!(slot.lock().await.is_none(), "the ended session is not kept");
    peer_task.await.expect("peer ok");
}
