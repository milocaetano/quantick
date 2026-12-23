//! Tests for [`crate::plugin`].

use quantick_feed_plugin::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode,
    PluginNoticeLevel, PluginSessionHub, PluginToHostMsg, PluginTradeSide, PluginTradeWire,
    connect_accepted_stream, generate_secret_hex,
};
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::*;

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

        let hello = PluginToHostMsg::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: "cedro-crystal".to_string(),
            version: "0.1.0".to_string(),
            secret: secret_clone,
            data_mode: PluginDataMode::Realtime,
            capabilities: PluginCapabilitiesWire {
                traded_volume: true,
                book_capture: true,
                ..PluginCapabilitiesWire::default()
            },
        };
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
fn configure_installed_plugins_and_spawn_registered_fallback() {
    use quantick_feed_plugin::{PLUGIN_MANIFEST_SCHEMA_V1, PluginCapabilityKind};

    let manifest = PluginManifest {
        schema: PLUGIN_MANIFEST_SCHEMA_V1,
        id: "cedro-test-unlaunchable".to_string(),
        name: "Cedro Test".to_string(),
        short_name: "CT".to_string(),
        chip: 'C',
        version: "0.1.0".to_string(),
        description: "Test manifest".to_string(),
        capabilities: vec![PluginCapabilityKind::MarketData],
        command: vec!["nonexistent-quantick-plugin-binary-xyz".to_string()],
        single_connection: true,
        bridged: false,
        default_symbols: vec!["WINFUT".to_string()],
    };

    configure_installed_plugins([(manifest, PathBuf::from("."))]);

    // Unregistered plugin falls back cleanly to spawn_unconfigured.
    let mut missing = spawn_registered("not-installed-plugin", "WINFUT");
    let notice = missing.notices.try_recv().expect("unconfigured notice");
    assert!(matches!(
        notice,
        FeedNotice::Attention { headline, .. }
            if headline.contains("not-installed-plugin") && headline.contains("WINFUT")
    ));

    // Registered plugin queues a starting Working notice (rather than unconfigured Attention).
    let mut registered = spawn_registered("cedro-test-unlaunchable", "WINFUT");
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

/// A workspace restores every tab at once: a plugin that fails its start is
/// started once for all of them, and again for one that asks after the wait.
#[tokio::test]
async fn tabs_that_asked_together_share_a_failed_start() {
    let (slot, starts) = (&HubSlot::default(), &std::cell::Cell::new(0));
    let ask = |asked_at, hold| {
        let start = async move {
            starts.set(starts.get() + 1);
            tokio::task::yield_now().await;
            Err(quantick_feed_plugin::PluginError::ExitedBeforeConnect {
                plugin_id: "fake".to_owned(),
                status: "exit code: 1".to_owned(),
            })
        };
        async move {
            let joined = join(slot, (asked_at, hold), "WINFUT", 10, start).await;
            joined.err().map(|refusal| refusal.reason)
        }
    };
    let together = Instant::now();
    let long = Duration::from_secs(60);
    let (first, second, third) = tokio::join!(
        ask(together, long),
        ask(together, long),
        ask(together, long)
    );
    assert!(first.is_some_and(|reason| reason.contains("exit code: 1")));
    assert!(second.is_some() && third.is_some());
    assert_eq!(starts.get(), 1);
    let later = Instant::now() + Duration::from_secs(1);
    assert!(ask(later, long).await.is_some());
    assert_eq!(starts.get(), 1, "a press too soon starts nothing");
    assert!(ask(later, Duration::ZERO).await.is_some());
    assert_eq!(starts.get(), 2);
}

#[test]
fn a_press_reaches_the_hub_with_its_time() {
    let at = Instant::now();
    let command = map_command(FeedCommand::Pressed { at }, None);
    assert_eq!(command, Some(SubscriberCommand::Restart { pressed_at: at }));
}
