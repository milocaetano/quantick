#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::latency::parse_forced_latency;
use super::*;

/// The next event about the tape. The quote facts a hello brings
/// (`PriceDecimals`, a withdrawn `DayReference`) have their own test.
async fn tape_event(events: &mut mpsc::Receiver<FeedEvent>) -> Option<FeedEvent> {
    loop {
        match events.recv().await {
            Some(FeedEvent::PriceDecimals(_) | FeedEvent::DayReference(_)) => {}
            other => return other,
        }
    }
}

/// A fixture bridge at server time +03:00: the hello's digits and the
/// settlement reach the tab windowed in UTC, and a reconnect's hello
/// withdraws the settlement before the new session reads its own.
#[tokio::test]
async fn a_reconnect_withdraws_the_last_sessions_settlement() {
    let mut ports = std::collections::BTreeMap::new();
    ports.insert("XAUUSD".to_string(), 19241_u16);
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19242".to_string(),
        ports,
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("XAUUSD", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = feed.events.recv().await else {
        panic!("expected the immediate empty backfill");
    };
    let hello = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"XAUUSD\",\"broker_symbol\":\"XAUUSD\",\"digits\":2,",
        "\"server_utc_offset_s\":10800}\n",
    );
    async fn dial() -> tokio::net::TcpStream {
        for _ in 0..50 {
            if let Ok(sock) = tokio::net::TcpStream::connect("127.0.0.1:19241").await {
                return sock;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nothing is listening on the mapped port");
    }
    async fn next(feed: &mut FeedHandle) -> FeedEvent {
        tokio::time::timeout(Duration::from_secs(5), feed.events.recv())
            .await
            .expect("timed out waiting for an event")
            .expect("feed closed")
    }
    let at = 1_784_824_300_000_i64;
    let mut sock = dial().await;
    let settled = format!("{{\"type\":\"settlement\",\"price\":\"4000.125\",\"time_ms\":{at}}}\n");
    sock.write_all((hello.to_owned() + &settled).as_bytes())
        .await
        .unwrap();
    sock.flush().await.unwrap();
    assert!(matches!(next(&mut feed).await, FeedEvent::PriceDecimals(2)));
    let FeedEvent::DayReference(Some(day)) = next(&mut feed).await else {
        panic!("expected the settlement");
    };
    assert_eq!(day.price, "4000.125".parse().unwrap());
    assert_eq!(day.from_ms, at - 10_800_000, "server time to UTC");
    let server_midnight = (at / 86_400_000 + 1) * 86_400_000;
    assert_eq!(day.until_ms, server_midnight - 10_800_000);
    drop(sock);

    let mut sock = dial().await;
    sock.write_all(hello.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    loop {
        match next(&mut feed).await {
            FeedEvent::DayReference(None) => break,
            FeedEvent::DayReference(Some(day)) => panic!("kept the last session's {day:?}"),
            _ => {}
        }
    }
    assert!(matches!(next(&mut feed).await, FeedEvent::PriceDecimals(2)));
}

#[test]
fn a_forced_split_parses_into_a_reading() {
    // The state this hook exists for only happens while a real venue is
    // running badly, so a validation run has to be able to ask for it.
    let split = parse_forced_latency("18112,17980,132,MT5").expect("a well-formed hook");
    assert_eq!(split.arrival_lag_ms, 18_112);
    assert_eq!(split.source_lag_ms, Some(17_980));
    assert_eq!(split.transport_lag_ms, Some(132));
    assert_eq!(split.hop, Some("MT5"));
    assert_eq!(split.prints, 1);
}

#[test]
fn the_hop_name_is_optional_but_the_numbers_are_not() {
    let unnamed = parse_forced_latency("900,800,100").expect("three fields is enough");
    assert_eq!(unnamed.hop, None);
    assert_eq!(unnamed.arrival_lag_ms, 900);
}

#[test]
fn a_malformed_forced_split_is_rejected_not_defaulted() {
    // A typo in a validation script must not photograph the wrong state and
    // call it a pass, so every one of these is a refusal.
    for bad in [
        "",
        "18112",
        "18112,17980",
        "18112,17980,x",
        "18112,17980,132,bridge,extra",
        "a,b,c",
        // A hop the feed cannot report. Refused rather than shown, so a
        // capture never claims a state the system has no way to produce.
        "18112,17980,132,Bridge",
        "18112,17980,132,the socket",
    ] {
        assert!(
            parse_forced_latency(bad).is_none(),
            "{bad:?} should be refused"
        );
    }
}
use tokio::io::AsyncWriteExt as _;

async fn notice_matching(
    notices: &mut mpsc::Receiver<FeedNotice>,
    predicate: impl Fn(&FeedNotice) -> bool,
) -> FeedNotice {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let notice = notices.recv().await.expect("notice channel closed");
            if predicate(&notice) {
                return notice;
            }
        }
    })
    .await
    .expect("timed out waiting for feed notice")
}

/// Spawn the feed on an ephemeral port and return its handle.
fn test_feed(symbol: &str) -> FeedHandle {
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:0".to_string(),
        side_source: Mt5SideSource::TickRule,
        // These tests are the bridge; a second one racing them would make
        // the assertions depend on whether python happens to be installed.
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    spawn(symbol, &settings, None)
}

#[test]
fn resolves_the_initial_backfill_immediately_and_answers_commands() {
    let mut feed = test_feed("WIN$N");

    // The UI contract: exactly one Backfilled reply, straight away.
    assert!(matches!(
        feed.events.blocking_recv(),
        Some(FeedEvent::Backfilled(trades)) if trades.is_empty()
    ));

    // Unsupported commands are answered, never left hanging.
    feed.commands
        .blocking_send(FeedCommand::LoadOlder { count: 100 })
        .unwrap();
    assert!(matches!(
        feed.events.blocking_recv(),
        Some(FeedEvent::HistoryPrepended(trades)) if trades.is_empty()
    ));
    feed.commands
        .blocking_send(FeedCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        })
        .unwrap();
    feed.commands
        .blocking_send(FeedCommand::RestartBookCapture {
            initial_generation: 2,
        })
        .unwrap();
    // Book channel stays open and empty.
    assert!(matches!(
        feed.book_events.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[tokio::test]
async fn a_bridge_session_flows_history_then_live_into_feed_events() {
    // End-to-end inside the app layer: fake bridge over real TCP. A fixed
    // high port (no other test binds one) because the bound address stays
    // internal to the feed thread.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19171".to_string(),
        side_source: Mt5SideSource::TickRule,
        // These tests are the bridge; a second one racing them would make
        // the assertions depend on whether python happens to be installed.
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(empty)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };
    assert!(empty.is_empty());

    // Give the listener a moment to bind, then connect as the bridge.
    let mut sock = None;
    for _ in 0..50 {
        match tokio::net::TcpStream::connect("127.0.0.1:19171").await {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut sock = sock.expect("could not reach the feed listener");

    let script = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":-10800}\n",
        "{\"type\":\"backfill_start\",\"count_hint\":3}\n",
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1000,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"100\",\"volume\":1,\"flags\":1080}\n",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1001,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"101\",\"volume\":1,\"flags\":1080}\n",
        "{\"type\":\"backfill_end\"}\n",
        "{\"type\":\"tick\",\"seq\":3,\"time_ms\":1002,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"100\",\"volume\":2,\"flags\":1080}\n",
    );
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    // History block: seq 1 honestly dropped (no context), seq 2 = buy.
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .expect("timed out waiting for history")
        .expect("feed closed");
    let FeedEvent::HistoryPrepended(history) = event else {
        panic!("expected the bridge history as a prepend");
    };
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].agg_id, 2);

    // Live tick: downtick = sell.
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .expect("timed out waiting for the live trade")
        .expect("feed closed");
    let FeedEvent::Live(trade) = event else {
        panic!("expected a live trade");
    };
    assert_eq!(trade.agg_id, 3);
    assert_eq!(trade.side, quantick_engine::Side::Sell);
    sock.write_all(b"{\"type\":\"tick\",\"seq\":6,\"time_ms\":1003,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"101\",\"volume\":1,\"flags\":1080}\n").await.unwrap();
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .unwrap();
    assert!(matches!(
        event,
        Some(FeedEvent::Continuity(
            quantick_sources::feed_event::FeedContinuity {
                gap: Some(quantick_sources::feed_event::FeedGap {
                    from_ms: 10_801_002,
                    to_ms: 10_801_003
                }),
                missing_messages: Some(2),
                non_monotonic: false,
            }
        ))
    ));
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .unwrap();
    assert!(matches!(event, Some(FeedEvent::Live(trade)) if trade.agg_id == 6));
}

#[tokio::test]
async fn a_mapped_symbol_listens_on_its_own_port_not_the_shared_one() {
    // The whole multi-symbol feature in one assertion: the port the map
    // names is the port a bridge finds. `listen_addr` deliberately points
    // somewhere else, so nothing here can pass by falling through to it.
    let mut ports = std::collections::BTreeMap::new();
    ports.insert("XAUUSD".to_string(), 19176_u16);
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19177".to_string(),
        ports,
        side_source: Mt5SideSource::TickRule,
        // This test is the bridge; a second one racing it would make the
        // assertions depend on whether python happens to be installed.
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("XAUUSD", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    let mut sock = None;
    for _ in 0..50 {
        match tokio::net::TcpStream::connect("127.0.0.1:19176").await {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut sock = sock.expect("nothing is listening on this symbol's mapped port");

    let script = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"XAUUSD\",\"broker_symbol\":\"XAUUSD\",\"digits\":2,",
        "\"server_utc_offset_s\":10800}\n",
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1000,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"4000.00\",\"volume\":1,\"flags\":1080}\n",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1001,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"4001.00\",\"volume\":1,\"flags\":1080}\n",
    );
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    // seq 1 has no tick-rule context; seq 2 is an uptick.
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .expect("timed out waiting for the trade")
        .expect("feed closed");
    let FeedEvent::Live(trade) = event else {
        panic!("expected a live trade off the mapped port");
    };
    assert_eq!(trade.agg_id, 2);
    assert_eq!(trade.side, quantick_engine::Side::Buy);

    // And the shared default was never bound for this symbol.
    assert!(
        tokio::net::TcpStream::connect("127.0.0.1:19177")
            .await
            .is_err(),
        "a mapped symbol must not also occupy the shared listen_addr"
    );
}

/// Two MetaTrader tabs, two symbols, two listeners — the shape §11 asks
/// for and the reason `[metatrader.ports]` exists.
///
/// The window opens one feed per tab, so this is what two MT5 tabs
/// actually do: each `spawn` resolves its own symbol through
/// `endpoint_for` and binds only that port. A bridge dialling either one
/// reaches the tab that asked for it, and neither can steal the other's.
#[tokio::test]
async fn two_symbols_listen_on_two_ports_at_once() {
    let mut ports = std::collections::BTreeMap::new();
    ports.insert("XAUUSD".to_string(), 19186_u16);
    ports.insert("US500".to_string(), 19187_u16);
    let settings = MetaTraderSettings {
        // Deliberately elsewhere: nothing here may pass by falling through
        // to the shared address.
        listen_addr: "127.0.0.1:19188".to_string(),
        ports,
        side_source: Mt5SideSource::TickRule,
        // These tests are the bridges; a real one racing them would make
        // the assertions depend on whether python happens to be installed.
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };

    // Two tabs' worth of feeds, alive at the same time.
    let mut gold = spawn("XAUUSD", &settings, None);
    let mut index = spawn("US500", &settings, None);
    for feed in [&mut gold, &mut index] {
        let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
            panic!("expected the immediate empty backfill");
        };
    }

    async fn dial(port: u16) -> tokio::net::TcpStream {
        for _ in 0..50 {
            if let Ok(sock) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                return sock;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("nothing is listening on port {port}");
    }

    let mut gold_sock = dial(19186).await;
    let mut index_sock = dial(19187).await;

    fn script(symbol: &str, first: &str, second: &str) -> String {
        format!(
            "{{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",\
             \"symbol\":\"{symbol}\",\"broker_symbol\":\"{symbol}\",\"digits\":2,\
             \"server_utc_offset_s\":10800}}\n\
             {{\"type\":\"tick\",\"seq\":1,\"time_ms\":1000,\"bid\":\"0\",\"ask\":\"0\",\
             \"last\":\"{first}\",\"volume\":1,\"flags\":1080}}\n\
             {{\"type\":\"tick\",\"seq\":2,\"time_ms\":1001,\"bid\":\"0\",\"ask\":\"0\",\
             \"last\":\"{second}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    // Distinct prices, so a trade arriving on the wrong feed is visible
    // rather than plausible.
    gold_sock
        .write_all(script("XAUUSD", "4000.00", "4001.00").as_bytes())
        .await
        .unwrap();
    gold_sock.flush().await.unwrap();
    index_sock
        .write_all(script("US500", "5000.00", "4999.00").as_bytes())
        .await
        .unwrap();
    index_sock.flush().await.unwrap();

    async fn next_trade(feed: &mut FeedHandle) -> quantick_engine::Trade {
        let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the trade")
            .expect("feed closed");
        let FeedEvent::Live(trade) = event else {
            panic!("expected a live trade");
        };
        trade
    }

    let gold_trade = next_trade(&mut gold).await;
    let index_trade = next_trade(&mut index).await;
    assert_eq!(
        gold_trade.price,
        rust_decimal::Decimal::new(400_100, 2),
        "the gold tab's port carries the gold bridge's prints"
    );
    assert_eq!(gold_trade.side, quantick_engine::Side::Buy, "an uptick");
    assert_eq!(
        index_trade.price,
        rust_decimal::Decimal::new(499_900, 2),
        "and the index tab's port its own"
    );
    assert_eq!(
        index_trade.side,
        quantick_engine::Side::Sell,
        "a downtick, so the two streams cannot have been crossed"
    );

    // Neither took the shared address on the way.
    assert!(
        tokio::net::TcpStream::connect("127.0.0.1:19188")
            .await
            .is_err(),
        "mapped symbols must leave the shared listen_addr free"
    );
}

#[test]
fn a_port_that_will_not_open_names_the_port_and_the_way_out() {
    // The failure multi-symbol charting made ordinary: two feeds asking
    // for one port. It used to reach a log line only, leaving the second
    // chart blank with nothing on screen to act on.
    let FeedNotice::Attention {
        headline,
        next_step,
        ..
    } = bind_failure_notice(
        "US500",
        &Mt5Error::Bind {
            addr: "127.0.0.1:9102".to_string(),
            message: "address already in use".to_string(),
        },
    )
    else {
        panic!("a dead listener must ask for attention");
    };
    assert!(headline.contains("US500"), "headline: {headline}");
    assert!(next_step.contains("127.0.0.1:9102"), "step: {next_step}");
    // All three causes are named, because this feed cannot tell which one
    // it is — and the one a config edit fixes is the least likely.
    assert!(
        next_step.contains("another tab") && next_step.contains("US500"),
        "the likeliest cause leads, and it names the symbol: {next_step}"
    );
    assert!(
        next_step.contains("another quantick"),
        "a second instance is a cause too: {next_step}"
    );
    assert!(
        next_step.contains("[metatrader.ports]"),
        "and so is a mapped collision: {next_step}"
    );
    assert!(
        next_step.contains("keeps retrying"),
        "the user must know freeing the port is enough: {next_step}"
    );
}

#[tokio::test]
async fn an_address_other_machines_could_reach_is_refused_and_named() {
    let settings = MetaTraderSettings {
        listen_addr: "0.0.0.0:19245".to_string(),
        side_source: Mt5SideSource::TickRule,
        // Autostart stays on; a command that cannot launch keeps a real
        // bridge out of the test whatever the listener decides.
        bridge_command: vec!["no-such-bridge".to_string()],
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };
    let notice = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Attention { .. })
    })
    .await;
    let FeedNotice::Attention { headline, .. } = notice else {
        unreachable!("the predicate matched an attention notice");
    };
    for part in [
        "listen_addr",
        "[metatrader]",
        "0.0.0.0:19245",
        "\"127.0.0.1:19245\"",
    ] {
        assert!(headline.contains(part), "{part}: {headline}");
    }
    let dialled = tokio::net::TcpStream::connect("127.0.0.1:19245").await;
    assert!(dialled.is_err(), "nothing was opened");

    // The closed feed still answers, so no loader hangs on it.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 10 })
        .await
        .expect("the feed is listening");
    let answered = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::HistoryPrepended(trades)) => return trades,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("a loader would hang here");
    assert!(answered.is_empty());
}

/// The failure behind "I picked the new contract and it never connects":
/// the port is briefly held — an old tab tearing down, a stale instance —
/// and the feed used to give up on it forever. Now it retries until the
/// port frees and the chart comes back with no user action at all.
#[tokio::test]
async fn a_taken_port_is_retried_until_it_frees() {
    // Hold the port before the feed spawns, so its first bind loses.
    let holder = tokio::net::TcpListener::bind("127.0.0.1:19191")
        .await
        .expect("hold the port");
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19191".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    // The failure reaches the user, and names the way out.
    let notice = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Attention { .. })
    })
    .await;
    let FeedNotice::Attention { next_step, .. } = notice else {
        unreachable!("the predicate matched an attention notice");
    };
    assert!(next_step.contains("127.0.0.1:19191"), "step: {next_step}");

    // A dead feed still answers commands while the port is taken.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 10 })
        .await
        .expect("the feed is listening");
    let answered = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::HistoryPrepended(trades)) => return trades,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("a loader would hang here");
    assert!(answered.is_empty());

    // Free the port. Nothing else is done: no restart, no new tab.
    drop(holder);

    // The retry binds, and a bridge connects as if nothing happened.
    let mut sock = None;
    for _ in 0..100 {
        match tokio::net::TcpStream::connect("127.0.0.1:19191").await {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    let mut sock = sock.expect("the feed never rebound the freed port");

    let script = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINV26\",\"digits\":0,",
        "\"server_utc_offset_s\":-10800}\n",
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1000,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"170000\",\"volume\":1,\"flags\":1080}\n",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1001,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"170005\",\"volume\":1,\"flags\":1080}\n",
    );
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    let event = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::Live(trade)) => return trade,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("timed out: the freed port never streamed");
    assert_eq!(event.agg_id, 2);
}

#[test]
fn a_session_reports_exactly_what_its_symbol_offers() {
    // An exchange contract on the Python bridge: prints trades, publishes
    // a book, sends candles, answers "load older".
    let exchange = session_capabilities(TapeKind::Trades, Some(10), true, 0, 0, true, false);
    assert!(exchange.traded_volume);
    assert!(exchange.book_capture);
    assert!(exchange.ohlcv_history);
    assert!(exchange.history_paging);

    // A broker-quoted CFD behind the Expert Advisor: none of the four.
    // Every fact comes from the same hello, and none is inferable from the
    // provider being MetaTrader.
    let cfd = session_capabilities(TapeKind::Quotes, None, false, 0, 0, false, false);
    assert!(!cfd.traded_volume);
    assert!(!cfd.book_capture);
    assert!(!cfd.ohlcv_history);
    assert!(!cfd.history_paging);

    // A bridge that subscribed to a DOM with no levels in it has no book
    // either — "declared" is not "has".
    assert!(!session_capabilities(TapeKind::Trades, Some(0), true, 0, 0, true, false).book_capture);

    // The four are independent: a CFD the Python bridge serves still has
    // candles and still pages, because the terminal keeps rates and ticks
    // for quoted symbols too.
    let quoted = session_capabilities(TapeKind::Quotes, None, true, 0, 0, true, false);
    assert!(quoted.ohlcv_history);
    assert!(quoted.history_paging);

    // And paging follows the bridge, not the venue: the same exchange
    // contract behind a bridge too old to read its socket offers no button.
    assert!(
        !session_capabilities(TapeKind::Trades, Some(10), true, 0, 0, false, false).history_paging
    );
}

#[tokio::test]
async fn a_quote_only_venue_withdraws_what_it_cannot_back() {
    // The Tickmill US500 case end to end: the bridge declares a venue that
    // prints nothing, and the chart's volume-based affordances have to go
    // dark before the user clicks one — while quotes still chart.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19173".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("US500", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };
    // Until a bridge says otherwise, the provider's optimistic answer holds.
    assert!(
        feed.capabilities.borrow().traded_volume,
        "the terminal usually streams a real tape; only this session says otherwise"
    );

    let mut sock = None;
    for _ in 0..50 {
        match tokio::net::TcpStream::connect("127.0.0.1:19173").await {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut sock = sock.expect("could not reach the feed listener");

    // Real US500 shape: quotes only, last "0.00", volume 0, flags BID|ASK,
    // and no book_levels at all.
    let script = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"US500\",\"broker_symbol\":\"US500\",\"digits\":2,",
        "\"server_utc_offset_s\":10800,\"tape\":\"quotes\"}\n",
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1000,\"bid\":\"7447.81\",\"ask\":\"7448.11\",\"last\":\"0.00\",\"volume\":0,\"flags\":6}\n",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1001,\"bid\":\"7447.82\",\"ask\":\"7448.12\",\"last\":\"0.00\",\"volume\":0,\"flags\":6}\n",
    );
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    // The quote charts: seq 1 has no tick-rule context, seq 2 is a buy at
    // the mid, one unit.
    let event = tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
        .await
        .expect("timed out waiting for the live print")
        .expect("feed closed");
    let FeedEvent::Live(trade) = event else {
        panic!("expected a live synthetic print");
    };
    assert_eq!(trade.agg_id, 2);
    assert_eq!(
        trade.price,
        rust_decimal::Decimal::from_str_exact("7447.97").unwrap()
    );
    assert_eq!(trade.quantity, rust_decimal::Decimal::ONE);

    // And the capability narrowed, so the toolbar's volume/dollar bars,
    // bubbles and heatmap disable themselves this frame.
    let caps = *feed.capabilities.borrow();
    assert!(!caps.traded_volume, "nothing here was ever traded");
    assert!(!caps.book_capture, "this symbol publishes no book");
}

#[tokio::test]
async fn a_first_session_keeps_the_slices_that_fill_it_in() {
    // The regression that broke the whole feature once. The reconnect
    // guard was armed by the *first* opening block instead of by a re-sent
    // one, so a normal open discarded every slice of its own session as
    // though it were a repeat: the trader got the block the chart paints
    // on and nothing behind it, and the only trace was
    // `MT5_OPENING_PAGE_AFTER_RESUME` in a log.
    //
    // Deliberately at this layer. `crates/feed-mt5` emits
    // `Mt5Event::OpeningPage` and knows nothing about reconnects; the guard
    // lives here, so a test one crate down passes while this is broken --
    // which is exactly what happened when it was first written.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19231".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            match tokio::net::TcpStream::connect("127.0.0.1:19231").await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        panic!("could not reach the feed listener");
    }

    fn tick(seq: u64, time_ms: i64, last: &str) -> String {
        format!(
            "{{\"type\":\"tick\",\"seq\":{seq},\"time_ms\":{time_ms},\"bid\":\"0\",\
             \"ask\":\"0\",\"last\":\"{last}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":0,\"history_paging\":true}\n",
    );

    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\"}\n");
    script.push_str(&tick(1, 5_000, "100"));
    script.push_str(&tick(2, 5_001, "101"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(_)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the opening block")
    else {
        panic!("expected the opening block");
    };

    // ...and the slice that fills the session in behind it must survive.
    let mut slice =
        String::from("{\"type\":\"history_start\",\"count_hint\":3,\"opening\":true}\n");
    slice.push_str(&tick(3, 1_000, "90"));
    slice.push_str(&tick(4, 1_001, "91"));
    slice.push_str(&tick(5, 1_002, "89"));
    slice.push_str("{\"type\":\"history_end\",\"opening\":true,\"remaining\":2}\n");
    sock.write_all(slice.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    let Some(FeedEvent::OpeningPrepended { trades, remaining }) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("the first session's own slice was dropped as a reconnect's")
    else {
        panic!("expected the opening slice, not another event");
    };
    assert_eq!(trades.len(), 2, "the slice is charted, not discarded");
    assert_eq!(
        remaining,
        Some(2),
        "and it says how much of the session is still coming"
    );
}

/// The tab keeps the newest notice, and the listener's "waiting" follows the
/// supervisor's report: a missing script must still be what the tab shows until
/// a bridge connects, also once a port that was taken frees.
#[tokio::test]
async fn a_missing_bridge_script_outlasts_the_wait_for_a_bridge() {
    let scratch = crate::scratch::ScratchDir::new("missing-bridge-script");
    let script = scratch.path().join("quantick_bridge.py");
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19243".to_string(),
        bridge_autostart: true,
        // Never spawned: the script is looked for first.
        bridge_command: vec![
            "quantick-test-no-such-interpreter".to_string(),
            script.to_string_lossy().into_owned(),
        ],
        ..MetaTraderSettings::default()
    };
    let holder = tokio::net::TcpListener::bind("127.0.0.1:19243")
        .await
        .expect("the test port is free");
    let mut feed = spawn("WIN$N", &settings, None);
    async fn next(feed: &mut FeedHandle) -> FeedNotice {
        tokio::time::timeout(Duration::from_secs(5), feed.notices.recv())
            .await
            .expect("timed out waiting for a notice")
            .expect("feed closed")
    }
    // The supervisor's report and the taken port, in either order.
    for _ in 0..2 {
        let notice = next(&mut feed).await;
        assert!(matches!(notice, FeedNotice::Attention { .. }), "{notice:?}");
    }
    drop(holder);

    // A bridge started by hand: "waiting" was said before it could connect.
    let mut bridge = None;
    for _ in 0..500 {
        bridge = tokio::net::TcpStream::connect("127.0.0.1:19243").await.ok();
        if bridge.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut bridge = bridge.expect("the feed listens");
    let hello = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":0}\n",
    );
    bridge.write_all(hello.as_bytes()).await.unwrap();
    bridge.flush().await.unwrap();
    let mut shown = None;
    loop {
        let notice = next(&mut feed).await;
        if notice == FeedNotice::Connected {
            break;
        }
        shown = Some(notice);
    }
    assert!(
        matches!(&shown, Some(FeedNotice::Attention { headline, .. })
            if headline == "The MetaTrader bridge script was not found"),
        "{shown:?}"
    );
}

/// One NDJSON line the feed wrote back to the fake bridge.
async fn read_request(sock: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt as _;
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut byte))
            .await
            .expect("timed out waiting for the feed's request")
            .expect("socket error reading the request");
        assert_eq!(read, 1, "the feed closed the socket mid-request");
        if byte[0] == b'\n' {
            return String::from_utf8(line).expect("the feed writes UTF-8");
        }
        line.push(byte[0]);
    }
}

#[tokio::test]
async fn load_older_pages_back_from_the_chart_s_oldest_trade() {
    // End to end at the app layer: the click leaves as a request carrying
    // the chart's own floor, the block comes back as a prepend, and the
    // floor moves so the *next* click reaches further rather than asking
    // for the same window again.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19193".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            match tokio::net::TcpStream::connect("127.0.0.1:19193").await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        panic!("could not reach the feed listener");
    }

    fn tick(seq: u64, time_ms: i64, last: &str) -> String {
        format!(
            "{{\"type\":\"tick\",\"seq\":{seq},\"time_ms\":{time_ms},\"bid\":\"0\",\
             \"ask\":\"0\",\"last\":\"{last}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":0,\"history_paging\":true}\n",
    );

    // Offset 0 keeps the arithmetic out of the way: this test is about the
    // cursor, and `bridge_server.rs` already pins the clock conversion.
    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\",\"count_hint\":3}\n");
    script.push_str(&tick(1, 5_000, "100"));
    script.push_str(&tick(2, 5_001, "101"));
    script.push_str(&tick(3, 5_002, "102"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    let Some(FeedEvent::HistoryPrepended(opening)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the opening block")
    else {
        panic!("expected the opening block as a prepend");
    };
    assert_eq!(opening.len(), 2, "the first tick has no side context");
    let capabilities = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Connected)
    })
    .await;
    assert_eq!(capabilities, FeedNotice::Connected);
    assert!(
        feed.capabilities.borrow().history_paging,
        "the session declared it, so the button is live"
    );

    // The trader clicks. The request must name 5_001 — the oldest trade the
    // chart actually holds — not 5_000, whose tick the mapper dropped.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    let request = read_request(&mut sock).await;
    assert_eq!(
        request, "{\"type\":\"load_older\",\"count\":2000,\"before_ms\":5001}",
        "the cursor is the chart's oldest trade, not its oldest tick"
    );

    // The bridge answers with a window that overlaps the cursor's own
    // millisecond — `copy_ticks_range` takes whole seconds, so this is the
    // ordinary case, not a broken bridge.
    let mut script = String::from("{\"type\":\"history_start\",\"count_hint\":3}\n");
    script.push_str(&tick(4, 4_000, "98"));
    script.push_str(&tick(5, 4_001, "99"));
    script.push_str(&tick(6, 5_001, "101"));
    script.push_str("{\"type\":\"history_end\",\"exhausted\":false}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    let Some(FeedEvent::HistoryPrepended(page)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the page")
    else {
        panic!("expected the page as a prepend");
    };
    assert_eq!(
        page.len(),
        1,
        "one tick had no side context and one repeated the cursor's millisecond"
    );
    assert_eq!(page[0].timestamp_ms, 4_001);

    // Clicking again reaches past the page, not back into it.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    let request = read_request(&mut sock).await;
    assert_eq!(
        request, "{\"type\":\"load_older\",\"count\":2000,\"before_ms\":4001}",
        "the floor moved with the page"
    );

    // This time the terminal reports it has nothing older. The button must
    // stop offering what nothing can back — the same rule the heatmap and
    // the volume affordances follow.
    assert!(feed.capabilities.borrow().history_paging);
    sock.write_all(
        b"{\"type\":\"history_start\"}\n{\"type\":\"history_end\",\"exhausted\":true}\n",
    )
    .await
    .unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(last)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the last page")
    else {
        panic!("an empty page is still a page");
    };
    assert!(last.is_empty());
    for _ in 0..50 {
        if !feed.capabilities.borrow().history_paging {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !feed.capabilities.borrow().history_paging,
        "the end of the tape withdraws the button"
    );
}

#[tokio::test]
async fn every_load_older_is_answered_exactly_once() {
    // The chart *counts* loads: `Tab::request_older_history` begins one for
    // every command it queues, and only a `HistoryPrepended` ends one. A
    // click the pager drops — because one page is already being walked —
    // must therefore still be answered, or the count never returns to zero
    // and "loading history…" stays on the chart for the rest of the
    // session.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19195".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            match tokio::net::TcpStream::connect("127.0.0.1:19195").await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        panic!("could not reach the feed listener");
    }

    fn tick(seq: u64, time_ms: i64, last: &str) -> String {
        format!(
            "{{\"type\":\"tick\",\"seq\":{seq},\"time_ms\":{time_ms},\"bid\":\"0\",\
             \"ask\":\"0\",\"last\":\"{last}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":0,\"history_paging\":true}\n",
    );

    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\"}\n");
    script.push_str(&tick(1, 5_000, "100"));
    script.push_str(&tick(2, 5_001, "101"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(_)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the opening block")
    else {
        panic!("expected the opening block");
    };

    // Two clicks, back to back. The first goes out; the second cannot,
    // because the bridge has not answered yet.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    let _first = read_request(&mut sock).await;
    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();

    // The dropped click is answered from the app layer, immediately.
    let Some(FeedEvent::HistoryPrepended(dropped)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("the dropped click was never answered: the spinner would never stop")
    else {
        panic!("expected an empty prepend for the dropped click");
    };
    assert!(dropped.is_empty());

    // And the real page still arrives, so the count reaches zero rather
    // than going negative or stalling at one.
    let mut script = String::from("{\"type\":\"history_start\"}\n");
    script.push_str(&tick(3, 4_000, "99"));
    script.push_str(&tick(4, 4_001, "98"));
    script.push_str("{\"type\":\"history_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(page)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the page")
    else {
        panic!("expected the page");
    };
    assert_eq!(page.len(), 1, "the page's first print has no predecessor");
}

#[tokio::test]
async fn a_page_that_maps_to_nothing_still_moves_the_next_request() {
    // Pre-open on WIN$N is thousands of quote-only ticks: the bridge walks
    // hours and the mapper produces no trades at all. Paging from the
    // oldest *trade* would re-request the identical window on every click
    // and the trader could never get past it, so the bridge reports how far
    // it searched and the cursor follows that.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19196".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            match tokio::net::TcpStream::connect("127.0.0.1:19196").await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        panic!("could not reach the feed listener");
    }

    fn tick(seq: u64, time_ms: i64, last: &str) -> String {
        format!(
            "{{\"type\":\"tick\",\"seq\":{seq},\"time_ms\":{time_ms},\"bid\":\"0\",\
             \"ask\":\"0\",\"last\":\"{last}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":0,\"history_paging\":true}\n",
    );

    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\"}\n");
    script.push_str(&tick(1, 9_000, "100"));
    script.push_str(&tick(2, 9_001, "101"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(_)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the opening block")
    else {
        panic!("expected the opening block");
    };

    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    assert_eq!(
        read_request(&mut sock).await,
        "{\"type\":\"load_older\",\"count\":2000,\"before_ms\":9001}"
    );

    // An empty page — the bridge searched back to 3 000 and mapped nothing.
    sock.write_all(
        b"{\"type\":\"history_start\"}\n\
          {\"type\":\"history_end\",\"exhausted\":false,\"scanned_to_ms\":3000}\n",
    )
    .await
    .unwrap();
    sock.flush().await.unwrap();
    let Some(FeedEvent::HistoryPrepended(empty)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the empty page")
    else {
        panic!("expected the empty page");
    };
    assert!(empty.is_empty());

    // The next click must reach past the searched stretch, not into it.
    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    assert_eq!(
        read_request(&mut sock).await,
        "{\"type\":\"load_older\",\"count\":2000,\"before_ms\":3000}",
        "an empty page that searched hours must still advance the cursor"
    );
}

#[tokio::test]
async fn load_older_answers_even_when_no_bridge_can_serve_it() {
    // The chart starts a loading indicator the moment it asks, and only a
    // prepend stops it. Nothing is connected here, so the reply has to come
    // from the app layer or the spinner runs forever.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19194".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };
    assert!(
        !feed.capabilities.borrow().history_paging,
        "nothing has connected, so nothing may promise history"
    );

    feed.commands
        .send(FeedCommand::LoadOlder { count: 2_000 })
        .await
        .unwrap();
    let Some(FeedEvent::HistoryPrepended(empty)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out: the request went unanswered")
    else {
        panic!("expected an empty prepend");
    };
    assert!(empty.is_empty());
}

#[tokio::test]
async fn reconnect_history_overlap_is_dropped_not_double_counted() {
    // The bridge re-sends its recent-history window on every session; the
    // overlap with trades already forwarded must not inflate the bars.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19172".to_string(),
        side_source: Mt5SideSource::TickRule,
        // These tests are the bridge; a second one racing them would make
        // the assertions depend on whether python happens to be installed.
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            match tokio::net::TcpStream::connect("127.0.0.1:19172").await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        }
        panic!("could not reach the feed listener");
    }

    fn tick(seq: u64, time_ms: i64, last: &str) -> String {
        format!(
            "{{\"type\":\"tick\",\"seq\":{seq},\"time_ms\":{time_ms},\"bid\":\"0\",\
             \"ask\":\"0\",\"last\":\"{last}\",\"volume\":1,\"flags\":1080}}\n"
        )
    }
    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"server_utc_offset_s\":-10800}\n",
    );

    // Session 1: history (1000, 1001) then a live tick at 1002.
    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\",\"count_hint\":2}\n");
    script.push_str(&tick(1, 1000, "100"));
    script.push_str(&tick(2, 1001, "101"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    script.push_str(&tick(3, 1002, "100"));
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    let Some(FeedEvent::HistoryPrepended(history)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for history")
    else {
        panic!("expected the bridge history as a prepend");
    };
    assert_eq!(history.len(), 1);
    let Some(FeedEvent::Live(live)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the live trade")
    else {
        panic!("expected the live trade");
    };
    assert_eq!(live.timestamp_ms, 1002 + 10_800_000);
    let connected = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Connected)
    })
    .await;
    assert_eq!(connected, FeedNotice::Connected);

    // Session 2 (reconnect): the re-sent window overlaps everything the
    // UI already has, plus one genuinely new tick at 1003.
    drop(sock);
    let reconnecting = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Reconnecting { headline } if headline.contains("disconnected"))
    })
    .await;
    assert!(matches!(reconnecting, FeedNotice::Reconnecting { .. }));
    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str("{\"type\":\"backfill_start\",\"count_hint\":4}\n");
    script.push_str(&tick(1, 1000, "100"));
    script.push_str(&tick(2, 1001, "101"));
    script.push_str(&tick(3, 1002, "100"));
    script.push_str(&tick(4, 1003, "102"));
    script.push_str("{\"type\":\"backfill_end\"}\n");
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    // The re-sent window reaches back past the last print the chart holds,
    // so there is no hole: no refill opens, none is reported, and the
    // unseen tail goes out on the history path, never as live.
    let Some(FeedEvent::Refilled(fresh)) =
        tokio::time::timeout(Duration::from_secs(5), tape_event(&mut feed.events))
            .await
            .expect("timed out waiting for the unseen tail")
    else {
        panic!("expected the unseen tail as recovered history");
    };
    // Only the unseen tail arrives; the overlap is dropped, not replayed.
    assert_eq!(fresh.len(), 1);
    let fresh = &fresh[0];
    assert_eq!(fresh.timestamp_ms, 1003 + 10_800_000);
    assert_eq!(fresh.agg_id, 4);
    assert!(
        feed.events.try_recv().is_err(),
        "a reconnect with no hole reports no refill"
    );
    let connected_again = notice_matching(&mut feed.notices, |notice| {
        matches!(notice, FeedNotice::Connected)
    })
    .await;
    assert_eq!(connected_again, FeedNotice::Connected);
}

#[tokio::test]
async fn the_candle_capability_rises_only_when_a_block_is_in_hand() {
    // The regression this exists for: MetaTrader used to publish
    // ohlcv_history=true from the moment it spawned. A consumer asked on
    // the first frame, got the honest empty answer, cached it — and then
    // saw no rising edge for the rest of the session, because the flag had
    // been true all along. The block arrived and was held forever.
    //
    // So the flag means "a block is in hand", and the sequence below is
    // exactly the one that used to fail: ask early, get nothing, watch the
    // flag rise when the block lands, ask again, get the bars.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19181".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };
    assert!(
        !feed.capabilities.borrow().ohlcv_history,
        "nothing has been pushed yet, so nothing may be advertised"
    );

    // Ask before anything exists, as a pane's first frame does.
    feed.commands
        .send(FeedCommand::FetchOhlcv {
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            span_ms: quantick_sources::ohlcv::TIME_HISTORY_SPAN_MS,
            slice_ms: None,
            before_ms: None,
        })
        .await
        .expect("the feed is listening");
    let early = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::OhlcvHistory { bars, .. }) => return bars,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("the early request must still be answered");
    assert!(early.is_empty(), "there was nothing to answer with");

    let mut sock = None;
    for _ in 0..50 {
        match tokio::net::TcpStream::connect("127.0.0.1:19181").await {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut sock = sock.expect("could not reach the feed listener");

    let script = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"rates\":true,\"server_utc_offset_s\":-10800}
",
        "{\"type\":\"rates_start\",\"interval_ms\":60000,\"count_hint\":2}
",
        "{\"type\":\"rate\",\"bars\":[",
        "[1784824260000,\"177790\",\"177850\",\"177780\",\"177800\",\"10\"],",
        "[1784824320000,\"177800\",\"177860\",\"177790\",\"177850\",\"20\"]]}
",
        "{\"type\":\"rates_end\"}
",
        // Two live ticks after the block. The feed drains one channel in
        // order, so a trade arriving proves the candles ahead of it were
        // already absorbed — no sleep, no guess about timing.
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1784824400000,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"177800\",\"volume\":1,\"flags\":1080}
",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1784824400001,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"177805\",\"volume\":1,\"flags\":1080}
",
    );
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();

    // Wait for the trade that follows the block: it is the ordering proof
    // that the candles have been absorbed and held.
    let live = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::Live(trade)) => return trade,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("timed out waiting for the trade after the candle block");
    assert_eq!(live.agg_id, 2);

    // The edge a consumer watches for: false while the early request was
    // answered empty, true now that the block is held. Without it there is
    // no second chance — nothing else tells anyone the answer changed.
    assert!(
        feed.capabilities.borrow().ohlcv_history,
        "the block is in hand, so the capability must have risen"
    );

    // Ask again on the strength of that edge — and ask for slices, which
    // a bridge serving from a block it already holds declines: there is
    // no venue round trip here for slicing to shorten.
    feed.commands
        .send(FeedCommand::FetchOhlcv {
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            span_ms: quantick_sources::ohlcv::TIME_HISTORY_SPAN_MS,
            slice_ms: Some(quantick_sources::ohlcv::OHLCV_SLICE_SPAN_MS),
            before_ms: None,
        })
        .await
        .expect("the feed is listening");

    let reply = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::OhlcvHistory {
                    interval_ms,
                    bars,
                    slice,
                }) => {
                    return (interval_ms, bars, slice);
                }
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("no reply: a pane would hang here");

    let (interval_ms, bars, slice) = reply;
    assert_eq!(
        slice,
        quantick_sources::ohlcv::OhlcvSlice::Last { complete: true },
        "a held block is answered once, whatever slicing was asked for"
    );
    assert_eq!(interval_ms, 60_000);
    assert_eq!(bars.len(), 2);
    // Converted out of the terminal's server clock, like every other MT5
    // timestamp.
    assert_eq!(bars[0].open_time, 1_784_824_260_000 + 10_800_000);
    assert_eq!(bars[0].close_time, bars[0].open_time + 59_999);
    assert_eq!(bars[1].open_time, bars[0].open_time + 60_000);
    assert_eq!(bars[0].volume(), rust_decimal::Decimal::from(10));
    assert_eq!(
        bars[0].delta(),
        rust_decimal::Decimal::ZERO,
        "no aggressor split exists in a MetaTrader candle"
    );
}

#[tokio::test]
async fn a_session_without_candles_still_answers_the_request() {
    // The Expert Advisor's case. Nothing is coming, and the request must
    // still resolve — an unanswered one is a pane that spins forever.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19182".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    feed.commands
        .send(FeedCommand::FetchOhlcv {
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            span_ms: quantick_sources::ohlcv::TIME_HISTORY_SPAN_MS,
            slice_ms: None,
            before_ms: None,
        })
        .await
        .expect("the feed is listening");

    let reply = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match tape_event(&mut feed.events).await {
                Some(FeedEvent::OhlcvHistory { bars, .. }) => return bars,
                Some(_) => {}
                None => panic!("feed closed"),
            }
        }
    })
    .await
    .expect("no reply even with no bridge: a pane would hang here");
    assert!(
        reply.is_empty(),
        "nothing was pushed, so nothing is claimed"
    );
}

#[tokio::test]
async fn an_empty_first_block_does_not_bury_the_one_that_follows() {
    // The latch bug. `ohlcv_history` only ever rises, so a first block that
    // arrived EMPTY — a cold terminal, a paging failure — used to be the
    // last word: the consumer cached that emptiness, watched for a rising
    // edge that could never come again, and the full block from the next
    // routine reconnect was held for the life of the process behind a pane
    // that had stopped asking.
    //
    // The generation is what has no ceiling. This also covers the empty
    // rates_end path, which until now no test exercised at all.
    let settings = MetaTraderSettings {
        listen_addr: "127.0.0.1:19183".to_string(),
        side_source: Mt5SideSource::TickRule,
        bridge_autostart: false,
        ..MetaTraderSettings::default()
    };
    let mut feed = spawn("WIN$N", &settings, None);
    let Some(FeedEvent::Backfilled(_)) = tape_event(&mut feed.events).await else {
        panic!("expected the immediate empty backfill");
    };

    async fn connect() -> tokio::net::TcpStream {
        for _ in 0..50 {
            if let Ok(sock) = tokio::net::TcpStream::connect("127.0.0.1:19183").await {
                return sock;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("could not reach the feed listener");
    }

    const HELLO: &str = concat!(
        "{\"type\":\"hello\",\"schema\":1,\"bridge\":\"test\",\"bridge_version\":\"0\",",
        "\"symbol\":\"WIN$N\",\"broker_symbol\":\"WINQ26\",\"digits\":0,",
        "\"rates\":true,\"server_utc_offset_s\":-10800}
",
    );
    // A tick after each block: the feed drains one channel in order, so a
    // trade arriving proves what preceded it was absorbed.
    const TICKS: &str = concat!(
        "{\"type\":\"tick\",\"seq\":1,\"time_ms\":1784824400000,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"177800\",\"volume\":1,\"flags\":1080}
",
        "{\"type\":\"tick\",\"seq\":2,\"time_ms\":1784824400001,\"bid\":\"0\",\"ask\":\"0\",\"last\":\"177805\",\"volume\":1,\"flags\":1080}
",
    );

    async fn next_live(feed: &mut FeedHandle) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match tape_event(&mut feed.events).await {
                    Some(FeedEvent::Live(_)) => return,
                    Some(_) => {}
                    None => panic!("feed closed"),
                }
            }
        })
        .await
        .expect("timed out waiting for the ordering tick");
    }

    async fn ask(feed: &mut FeedHandle) -> Vec<quantick_engine::Bar> {
        feed.commands
            .send(FeedCommand::FetchOhlcv {
                interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
                span_ms: quantick_sources::ohlcv::TIME_HISTORY_SPAN_MS,
                slice_ms: None,
                before_ms: None,
            })
            .await
            .expect("the feed is listening");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match tape_event(&mut feed.events).await {
                    Some(FeedEvent::OhlcvHistory { bars, .. }) => return bars,
                    Some(_) => {}
                    None => panic!("feed closed"),
                }
            }
        })
        .await
        .expect("every request must be answered")
    }

    // Session 1: the bridge promises candles and delivers an empty block —
    // exactly what a cold terminal or a failed paging walk produces.
    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str(
        "{\"type\":\"rates_start\",\"interval_ms\":60000,\"count_hint\":0}
",
    );
    script.push_str(
        "{\"type\":\"rates_end\"}
",
    );
    script.push_str(TICKS);
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    next_live(&mut feed).await;

    let first_generation = feed.capabilities.borrow().ohlcv_generation;
    assert!(
        feed.capabilities.borrow().ohlcv_history,
        "a block arrived, even an empty one"
    );
    assert_eq!(first_generation, 1, "the answer changed once");
    assert!(
        ask(&mut feed).await.is_empty(),
        "the block really was empty"
    );

    // Session 2: the routine reconnect, this time with real candles.
    //
    // Wait for the feed to notice session 1 died before dialing again. A
    // reconnect that beats the teardown is refused as busy — correctly, and
    // that is a different test's subject.
    drop(sock);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match feed.notices.recv().await {
                Some(FeedNotice::Reconnecting { .. }) => return,
                Some(_) => {}
                None => panic!("notice channel closed"),
            }
        }
    })
    .await
    .expect("the feed must report the lost session");
    let mut sock = connect().await;
    let mut script = String::from(HELLO);
    script.push_str(
        "{\"type\":\"rates_start\",\"interval_ms\":60000,\"count_hint\":2}
",
    );
    script.push_str(
        "{\"type\":\"rate\",\"bars\":[[1784824260000,\"177790\",\"177850\",\"177780\",\"177800\",\"10\"],             [1784824320000,\"177800\",\"177860\",\"177790\",\"177850\",\"20\"]]}
",
    );
    script.push_str(
        "{\"type\":\"rates_end\"}
",
    );
    script.push_str(TICKS);
    sock.write_all(script.as_bytes()).await.unwrap();
    sock.flush().await.unwrap();
    next_live(&mut feed).await;

    // `ohlcv_history` was already true and stayed true — there is no second
    // rising edge to see. The generation is the only thing that moved, and
    // it is what tells a consumer holding an empty block to ask again.
    assert!(feed.capabilities.borrow().ohlcv_history);
    assert!(
        feed.capabilities.borrow().ohlcv_generation > first_generation,
        "the answer changed again; without this the full block is unreachable"
    );
    assert_eq!(ask(&mut feed).await.len(), 2, "and now it is the real one");
}
