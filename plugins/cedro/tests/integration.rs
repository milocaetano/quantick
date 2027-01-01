//! End-to-end integration tests with local mock Cedro Crystal PRO TCP servers and a local mock
//! Quantick Host TCP listener using the canonical Protocol v1 wire schema.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use quantick_plugin_cedro::cedro_client::{CedroConfig, DEFAULT_READER_CHANNEL_CAPACITY};
use quantick_plugin_cedro::plugin_wire::{BridgeOptions, run_bridge};
use quantick_plugin_cedro::take_over::TapeDirs;

async fn cedro_handshake(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
) {
    writer.write_all(b"Connecting...\r\n").await.unwrap();
    writer.flush().await.unwrap();
    let mut key_line = String::new();
    reader.read_line(&mut key_line).await.unwrap();
    assert_eq!(key_line.trim(), "TESTKEY");

    // Deliberately omit trailing newline on Username: to verify prompt handling without \n.
    writer.write_all(b"Username:").await.unwrap();
    writer.flush().await.unwrap();
    let mut user_line = String::new();
    reader.read_line(&mut user_line).await.unwrap();
    assert_eq!(user_line.trim(), "trader1");

    writer.write_all(b"Password:").await.unwrap();
    writer.flush().await.unwrap();
    let mut pass_line = String::new();
    reader.read_line(&mut pass_line).await.unwrap();
    assert_eq!(pass_line.trim(), "secret123");

    writer.write_all(b"You are connected\r\n").await.unwrap();
    writer.flush().await.unwrap();
}

async fn read_host_json(
    lines: &mut tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
) -> Value {
    let line = timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("timed out waiting for Plugin->Host NDJSON line")
        .expect("I/O error reading Plugin->Host line")
        .expect("unexpected EOF from plugin");
    serde_json::from_str(&line).expect("invalid JSON from plugin")
}

async fn write_host_json(writer: &mut tokio::net::tcp::OwnedWriteHalf, val: Value) {
    let mut s = serde_json::to_string(&val).unwrap();
    s.push('\n');
    writer.write_all(s.as_bytes()).await.unwrap();
    writer.flush().await.unwrap();
}

#[test]
fn cedro_config_debug_redacts_secrets() {
    let cfg = CedroConfig {
        hosts: vec!["cd302.cedrotech.com:81".into()],
        user: "trader1".into(),
        password: "super-secret-password".into(),
        software_key: "super-secret-key".into(),
        connect_timeout: Duration::from_secs(5),
        handshake_timeout: Duration::from_secs(5),
        reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
    };
    let rendered = format!("{cfg:?}");
    assert!(!rendered.contains("super-secret-password"));
    assert!(!rendered.contains("super-secret-key"));
    assert!(rendered.contains("[REDACTED]"));
}

#[tokio::test]
async fn end_to_end_handshake_trades_book_candles_quotes_usq_and_quit() {
    let cedro_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cedro_addr = cedro_listener.local_addr().unwrap();

    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();

    let saw_quit = Arc::new(AtomicBool::new(false));
    let saw_quit_srv = Arc::clone(&saw_quit);
    let saw_usq = Arc::new(AtomicBool::new(false));
    let saw_usq_srv = Arc::clone(&saw_usq);

    let cedro_task = tokio::spawn(async move {
        let (stream, _) = cedro_listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);

        cedro_handshake(&mut reader, &mut write_half).await;

        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await.unwrap();
            if n == 0 {
                break;
            }
            let cmd = line.trim();
            if cmd == "GTC" {
                write_half
                    .write_all(b"GTC:20260415090000\r\n")
                    .await
                    .unwrap();
            } else if cmd == "GUP PM" {
                write_half.write_all(b"GUP:PM:B3:R\r\n").await.unwrap();
            } else if cmd == "SQT WINFUT" {
                // Send two incremental quote lines to verify BTreeMap merge.
                write_half
                    .write_all(
                        b"T:WINFUT:090001:1:20260415:2:131850:13:131500:14:131800:110:5:96:RT!\r\n",
                    )
                    .await
                    .unwrap();
                write_half
                    .write_all(b"T:WINFUT:090002:11:132100:12:131400!\r\n")
                    .await
                    .unwrap();
            } else if cmd == "USQ WINFUT" {
                saw_usq_srv.store(true, Ordering::SeqCst);
            } else if cmd == "GQT WINFUT S" {
                // Snapshot trade + end marker + live trade.
                write_half
                    .write_all(b"V:WINFUT:A:090001000:131800:120:45:10:1:0:A:0\r\n")
                    .await
                    .unwrap();
                write_half.write_all(b"V:WINFUT:E\r\n").await.unwrap();
                write_half
                    .write_all(b"V:WINFUT:A:090005500:131805:85:120:5:2:0:V:0\r\n")
                    .await
                    .unwrap();
            } else if cmd == "BQT WINFUT" {
                write_half
                    .write_all(b"B:WINFUT:A:0:A:131800:20:85:15040900:1:L\r\n")
                    .await
                    .unwrap();
                write_half
                    .write_all(b"B:WINFUT:A:0:V:131805:15:3:15040900:2:L\r\n")
                    .await
                    .unwrap();
                write_half.write_all(b"B:WINFUT:E\r\n").await.unwrap();
                // Post-snapshot update and deletion.
                write_half
                    .write_all(b"B:WINFUT:U:0:0:V:131805:25:3:15040901:2:L\r\n")
                    .await
                    .unwrap();
                write_half.write_all(b"B:WINFUT:D:1:A:0\r\n").await.unwrap();
            } else if cmd.starts_with("GCH WINFUT N ") {
                let parts: Vec<&str> = cmd.split_whitespace().collect();
                let req_id = parts[3];
                // The real server echoes the id upper-cased.
                let echoed = req_id.to_ascii_uppercase();
                assert!(req_id.len() <= 14);
                assert_eq!(parts[4], "5");
                let candle_line = format!(
                    "H:WINFUT:{echoed}:131900:131800:131950:131780:131500:420:1500:197850000:202604150905:0\r\n"
                );
                let end_line = format!("H:WINFUT:{echoed}:E\r\n");
                write_half.write_all(candle_line.as_bytes()).await.unwrap();
                write_half.write_all(end_line.as_bytes()).await.unwrap();
            } else if cmd == "QUIT" {
                saw_quit_srv.store(true, Ordering::SeqCst);
                break;
            }
            write_half.flush().await.unwrap();
        }
    });

    let opts = BridgeOptions {
        host_addr: host_addr.to_string(),
        token: "aabbccdd".to_string(),
        default_symbols: vec!["WINFUT".into(), "WDOFUT".into(), "PETR4".into()],
        cedro_config: Some(CedroConfig {
            hosts: vec![cedro_addr.to_string()],
            user: "trader1".into(),
            password: "secret123".into(),
            software_key: "TESTKEY".into(),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(3),
            reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
        }),
        missing_credentials_notice: None,
        reconnect_delay: Duration::from_millis(100),
        tapes: None,
    };

    let bridge_task = tokio::spawn(run_bridge(opts));

    let (host_stream, _): (TcpStream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();

    // 1. Verify canonical `hello` is the first line.
    let hello = read_host_json(&mut h_lines).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["plugin_id"], "cedro-crystal");
    assert_eq!(hello["secret"], "aabbccdd");
    assert_eq!(hello["data_mode"], "unknown");
    assert_eq!(hello["capabilities"]["book_capture"], true);
    assert_eq!(hello["capabilities"]["ohlcv_history"], true);
    assert_eq!(hello["capabilities"]["history_paging"], false);

    // 2. Verify canonical ping/pong, list_symbols, load_older.
    write_host_json(&mut h_write, json!({"type": "ping", "seq": 42})).await;
    let pong = read_host_json(&mut h_lines).await;
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["seq"], 42);

    write_host_json(
        &mut h_write,
        json!({"type": "list_symbols", "request_id": 9, "query": "WIN"}),
    )
    .await;
    let symbols = read_host_json(&mut h_lines).await;
    assert_eq!(symbols["type"], "symbols_list");
    assert_eq!(symbols["request_id"], 9);
    assert_eq!(symbols["symbols"][0]["symbol"], "WINFUT");
    assert_eq!(symbols["symbols"][0]["exchange"], "B3");

    write_host_json(
        &mut h_write,
        json!({
            "type": "load_older",
            "request_id": 8,
            "symbol": "WINFUT",
            "before_ms": 1_700_000_000_000_i64,
            "count": 500
        }),
    )
    .await;
    let prepended = read_host_json(&mut h_lines).await;
    assert_eq!(prepended["type"], "history_prepended");
    assert_eq!(prepended["request_id"], 8);
    assert_eq!(prepended["trades"], json!([]));
    assert_eq!(prepended["exhausted"], true);

    // 3. Subscribe tape (also subscribes SQT) and verify quote merge + symbol_capabilities + tape_backfill + live trade.
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_tape", "symbol": "WINFUT", "backfill_count": 500}),
    )
    .await;

    let mut saw_merged_quote = false;
    let mut saw_symbol_caps = false;
    let mut saw_backfill = false;
    let mut saw_live_trade = false;
    let mut saw_connected = false;
    while !(saw_merged_quote && saw_symbol_caps && saw_backfill && saw_live_trade && saw_connected)
    {
        let msg = read_host_json(&mut h_lines).await;
        match msg["type"].as_str().unwrap_or("") {
            // The host holds the tab's link at "connecting" until a
            // `connected` notice, and ignores arrivals until then: it lands
            // once the backfill is out and before the first live print.
            "notice" if msg["level"] == "connected" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert!(saw_backfill, "connected must follow the tape backfill");
                assert!(
                    !saw_live_trade,
                    "connected must precede the first live trade"
                );
                saw_connected = true;
            }
            "symbol_capabilities" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert_eq!(msg["data_mode"], "realtime");
                saw_symbol_caps = true;
            }
            "quote_reference" => {
                if msg["high"] == "132100" {
                    assert_eq!(msg["prev_close"], "131500");
                    assert_eq!(msg["open"], "131800");
                    assert_eq!(msg["low"], "131400");
                    assert_eq!(msg["last"], "131850");
                    saw_merged_quote = true;
                }
            }
            "tape_backfill" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert_eq!(msg["complete"], true);
                assert_eq!(msg["trades"].as_array().unwrap().len(), 1);
                assert_eq!(msg["trades"][0]["price"], "131800");
                assert_eq!(msg["trades"][0]["quantity"], "10");
                assert_eq!(msg["trades"][0]["side"], "buy");
                saw_backfill = true;
            }
            "trade" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert_eq!(msg["trade"]["price"], "131805");
                assert_eq!(msg["trade"]["quantity"], "5");
                assert_eq!(msg["trade"]["side"], "sell");
                saw_live_trade = true;
            }
            _ => {}
        }
    }

    // 4. Subscribe book. The snapshot, the `U` and the `D` arrive inside one
    // flush window, so the host gets one image carrying the net book.
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_book", "symbol": "WINFUT", "depth": 20}),
    )
    .await;

    let snap = read_host_json(&mut h_lines).await;
    assert_eq!(snap["type"], "book_snapshot");
    assert_eq!(snap["sequence"], 1);
    assert_eq!(snap["bids"], json!([]));
    assert_eq!(snap["asks"], json!([{"price": "131805", "quantity": "25"}]));

    // 5. Fetch historical candles (`GCH`) using canonical `interval_ms`/`span_ms`.
    write_host_json(
        &mut h_write,
        json!({
            "type": "fetch_ohlcv",
            "request_id": 7,
            "symbol": "WINFUT",
            "interval_ms": 300_000,
            "span_ms": 30_000_000,
            "before_ms": null
        }),
    )
    .await;

    let hist = read_host_json(&mut h_lines).await;
    assert_eq!(hist["type"], "ohlcv_history");
    assert_eq!(hist["request_id"], 7);
    assert_eq!(hist["symbol"], "WINFUT");
    assert_eq!(hist["interval_ms"], 300_000);
    assert_eq!(hist["is_last"], true);
    assert_eq!(hist["candles"].as_array().unwrap().len(), 1);
    assert_eq!(hist["candles"][0]["open"], "131800");
    assert_eq!(hist["candles"][0]["close"], "131900");
    assert_eq!(hist["candles"][0]["trade_count"], 420);

    // 6. Unsubscribe both tape & book and verify `USQ WINFUT` is sent once neither needs it.
    write_host_json(
        &mut h_write,
        json!({"type": "unsubscribe_tape", "symbol": "WINFUT"}),
    )
    .await;
    write_host_json(
        &mut h_write,
        json!({"type": "unsubscribe_book", "symbol": "WINFUT"}),
    )
    .await;

    // 7. Send shutdown and verify Cedro receives `USQ` and `QUIT`.
    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    cedro_task.await.unwrap();
    assert!(
        saw_usq.load(Ordering::SeqCst),
        "Cedro server did not receive USQ WINFUT"
    );
    assert!(
        saw_quit.load(Ordering::SeqCst),
        "Cedro server did not receive QUIT"
    );
}

#[tokio::test]
async fn stops_auto_reconnect_on_e6_duplicate_login_and_emits_attention_notice() {
    let cedro_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cedro_addr = cedro_listener.local_addr().unwrap();

    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();

    let connect_count = Arc::new(AtomicUsize::new(0));
    let connect_count_srv = Arc::clone(&connect_count);

    let cedro_task = tokio::spawn(async move {
        while let Ok((stream, _)) = cedro_listener.accept().await {
            connect_count_srv.fetch_add(1, Ordering::SeqCst);
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            cedro_handshake(&mut reader, &mut write_half).await;
            write_half
                .write_all(b"E:6:User already logged in\r\n")
                .await
                .unwrap();
            write_half.flush().await.unwrap();
            let _ = write_half.shutdown().await;
        }
    });

    let opts = BridgeOptions {
        host_addr: host_addr.to_string(),
        token: "tok_e6".into(),
        default_symbols: vec!["WINFUT".into()],
        cedro_config: Some(CedroConfig {
            hosts: vec![cedro_addr.to_string()],
            user: "trader1".into(),
            password: "secret123".into(),
            software_key: "TESTKEY".into(),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(3),
            reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
        }),
        missing_credentials_notice: None,
        reconnect_delay: Duration::from_millis(60),
        tapes: None,
    };

    let bridge_task = tokio::spawn(run_bridge(opts));

    let (host_stream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();

    let _hello = read_host_json(&mut h_lines).await;
    let notice = read_host_json(&mut h_lines).await;
    assert_eq!(notice["type"], "notice");
    assert_eq!(notice["level"], "attention");
    assert!(notice["headline"].as_str().unwrap().contains("E:6"));

    // Wait longer than several reconnect intervals and confirm we NEVER reconnected.
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert_eq!(
        connect_count.load(Ordering::SeqCst),
        1,
        "Plugin must NOT auto-reconnect after E:6"
    );

    // FetchOhlcv while disconnected must immediately resolve with empty is_last=true.
    write_host_json(
        &mut h_write,
        json!({
            "type": "fetch_ohlcv",
            "request_id": 77,
            "symbol": "WINFUT",
            "interval_ms": 300_000,
            "span_ms": 3_000_000
        }),
    )
    .await;
    let empty_hist = read_host_json(&mut h_lines).await;
    assert_eq!(empty_hist["type"], "ohlcv_history");
    assert_eq!(empty_hist["request_id"], 77);
    assert_eq!(empty_hist["candles"], json!([]));
    assert_eq!(empty_hist["is_last"], true);

    // Host control loop still responds cleanly while locked out.
    write_host_json(&mut h_write, json!({"type": "ping", "seq": 99})).await;
    let pong = read_host_json(&mut h_lines).await;
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["seq"], 99);

    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    cedro_task.abort();
}

#[tokio::test]
async fn follows_e12_redirect_and_resubscribes_active_symbols() {
    let srv1 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr1 = srv1.local_addr().unwrap();

    let srv2 = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = srv2.local_addr().unwrap();

    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();

    let saw_quit_srv2 = Arc::new(AtomicBool::new(false));
    let saw_quit_srv2_flag = Arc::clone(&saw_quit_srv2);

    // Server 1 accepts login, waits for `GQT WINFUT S`, then redirects to Server 2 via `E:12`.
    let t1 = tokio::spawn(async move {
        let (stream, _) = srv1.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        cedro_handshake(&mut reader, &mut w).await;

        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await.unwrap();
            if n == 0 {
                break;
            }
            if line.trim() == "GQT WINFUT S" {
                let redirect = format!("E:12:{addr2}\r\n");
                w.write_all(redirect.as_bytes()).await.unwrap();
                w.flush().await.unwrap();
                break;
            }
        }
    });

    // Server 2 receives the redirected connection, re-subscribed `GQT WINFUT S`, streams a trade,
    // and verifies `QUIT`.
    let t2 = tokio::spawn(async move {
        let (stream, _) = srv2.accept().await.unwrap();
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);
        cedro_handshake(&mut reader, &mut w).await;

        let mut line = String::new();
        loop {
            line.clear();
            let n = reader.read_line(&mut line).await.unwrap();
            if n == 0 {
                break;
            }
            let cmd = line.trim();
            if cmd == "GTC" {
                w.write_all(b"GTC:20260415100000\r\n").await.unwrap();
            } else if cmd == "GQT WINFUT S" {
                w.write_all(b"V:WINFUT:E\r\n").await.unwrap();
                w.write_all(b"V:WINFUT:A:100001000:132000:10:20:3:99:0:A:0\r\n")
                    .await
                    .unwrap();
            } else if cmd == "QUIT" {
                saw_quit_srv2_flag.store(true, Ordering::SeqCst);
                break;
            }
            w.flush().await.unwrap();
        }
    });

    let opts = BridgeOptions {
        host_addr: host_addr.to_string(),
        token: "tok_e12".into(),
        default_symbols: vec!["WINFUT".into()],
        cedro_config: Some(CedroConfig {
            hosts: vec![addr1.to_string()],
            user: "trader1".into(),
            password: "secret123".into(),
            software_key: "TESTKEY".into(),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(3),
            reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
        }),
        missing_credentials_notice: None,
        reconnect_delay: Duration::from_millis(100),
        tapes: None,
    };

    let bridge_task = tokio::spawn(run_bridge(opts));

    let (host_stream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();

    let _hello = read_host_json(&mut h_lines).await;

    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_tape", "symbol": "WINFUT"}),
    )
    .await;

    // Wait for the live trade streamed from Server 2 after E:12 redirect + re-subscription.
    loop {
        let msg = read_host_json(&mut h_lines).await;
        if msg["type"] == "trade" {
            assert_eq!(msg["symbol"], "WINFUT");
            assert_eq!(msg["trade"]["price"], "132000");
            assert_eq!(msg["trade"]["quantity"], "3");
            assert_eq!(msg["trade"]["side"], "buy");
            break;
        }
    }

    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    t1.await.unwrap();
    t2.await.unwrap();
    assert!(saw_quit_srv2.load(Ordering::SeqCst));
}

/// One plugin run: Cedro answers `GQT WINZ26 S` with `snapshot` then the end marker and `live`;
/// returns every Plugin->Host line up to the live trade, then shuts the bridge down.
async fn journaled_session(tape_dir: &std::path::Path, snapshot: &str, live: &str) -> Vec<Value> {
    let cedro_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cedro_addr = cedro_listener.local_addr().unwrap();
    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();
    let answer = format!("{snapshot}V:WINZ26:E\r\n{live}");

    let cedro_task = tokio::spawn(async move {
        let (stream, _) = cedro_listener.accept().await.unwrap();
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);
        cedro_handshake(&mut reader, &mut write_half).await;
        let mut line = String::new();
        while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
            match line.trim() {
                "GTC" => write_half
                    .write_all(b"GTC:20261215090000\r\n")
                    .await
                    .unwrap(),
                "GQT WINZ26 S" => write_half.write_all(answer.as_bytes()).await.unwrap(),
                _ => {}
            }
            write_half.flush().await.unwrap();
            line.clear();
        }
    });

    let opts = BridgeOptions {
        host_addr: host_addr.to_string(),
        token: "tok".into(),
        default_symbols: vec!["WINZ26".into()],
        cedro_config: Some(CedroConfig {
            hosts: vec![cedro_addr.to_string()],
            user: "trader1".into(),
            password: "secret123".into(),
            software_key: "TESTKEY".into(),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(3),
            reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
        }),
        missing_credentials_notice: None,
        reconnect_delay: Duration::from_millis(100),
        tapes: Some(TapeDirs {
            dir: tape_dir.to_path_buf(),
            old: None,
        }),
    };
    let bridge_task = tokio::spawn(run_bridge(opts));
    let (host_stream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();
    let _hello = read_host_json(&mut h_lines).await;
    // Let the session date (`GTC`) land before the tape is asked for.
    tokio::time::sleep(Duration::from_millis(150)).await;
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_tape", "symbol": "WINZ26", "backfill_count": 1000}),
    )
    .await;
    let mut seen = Vec::new();
    loop {
        let msg = read_host_json(&mut h_lines).await;
        let done = msg["type"] == "trade" || msg["type"] == "trades_batch";
        seen.push(msg);
        if done {
            break;
        }
    }
    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    cedro_task.abort();
    seen
}

#[tokio::test]
async fn a_reopened_plugin_backfills_the_journal_and_marks_the_closed_stretch() {
    let tape_dir = std::env::temp_dir().join(format!("cedro-reopen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tape_dir);

    // First run: one snapshot print, one live print at 09:00:05.500 BRT.
    journaled_session(
        &tape_dir,
        "V:WINZ26:A:090001000:131800:120:45:10:1:0:A:0\r\n",
        "V:WINZ26:A:090005500:131805:85:120:5:2:0:V:0\r\n",
    )
    .await;
    // Reopened half an hour later: Cedro's snapshot no longer reaches back to the first run.
    let seen = journaled_session(
        &tape_dir,
        "V:WINZ26:A:093000000:131900:120:45:3:3:0:A:0\r\n",
        "V:WINZ26:A:093001000:131905:85:120:1:4:0:V:0\r\n",
    )
    .await;
    let _ = std::fs::remove_dir_all(&tape_dir);

    let of_type = |kind: &str| seen.iter().find(|m| m["type"] == kind).cloned();
    let backfill = of_type("tape_backfill").expect("a backfill");
    let ids: Vec<_> = backfill["trades"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["trade_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["1", "2", "3"], "journal first, then the snapshot");
    let gap = of_type("tape_gap").expect("the closed stretch is marked");
    // 09:00:05.500 and 09:30:00.000 BRT on 2026-12-15, in UTC milliseconds.
    assert_eq!(gap["from_ms"], 1_797_336_005_500_i64);
    assert_eq!(gap["to_ms"], 1_797_337_800_000_i64);
}

/// A print whose time cannot be read is skipped, in the snapshot and live,
/// never stamped with this PC's clock.
#[tokio::test]
async fn a_print_with_an_unreadable_time_between_two_good_ones_is_skipped() {
    let tape_dir = std::env::temp_dir().join(format!("cedro-untimed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tape_dir);
    let seen = journaled_session(
        &tape_dir,
        "V:WINZ26:A:090001000:131800:120:45:10:1:0:A:0\r\n\
         V:WINZ26:A:996099000:131805:120:45:10:2:0:A:0\r\n\
         V:WINZ26:A:090002000:131810:120:45:10:3:0:A:0\r\n",
        "V:WINZ26:A:xx:131815:85:120:5:4:0:V:0\r\n\
         V:WINZ26:A:090005500:131820:85:120:5:5:0:V:0\r\n",
    )
    .await;
    let _ = std::fs::remove_dir_all(&tape_dir);

    let ids: Vec<_> = seen
        .iter()
        .flat_map(|msg| match msg["type"].as_str() {
            Some("tape_backfill") => msg["trades"].as_array().unwrap().clone(),
            Some("trade") => vec![msg["trade"].clone()],
            _ => Vec::new(),
        })
        .map(|print| print["trade_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["1", "3", "5"]);
}

#[tokio::test]
async fn a_cedro_reconnect_resends_only_what_the_host_does_not_hold() {
    let tape_dir = std::env::temp_dir().join(format!("cedro-resend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tape_dir);
    let cedro_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cedro_addr = cedro_listener.local_addr().unwrap();
    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();
    let one = "V:WINZ26:A:090001000:131800:120:45:10:1:0:A:0\r\n";
    let two = "V:WINZ26:A:090005500:131805:85:120:5:2:0:V:0\r\n";
    let three = "V:WINZ26:A:090007000:131810:85:120:5:3:0:V:0\r\n";
    let four = "V:WINZ26:A:090008000:131815:85:120:5:4:0:V:0\r\n";
    // The first session drops after its live print; the second replays the whole day.
    let answers = [
        format!("{one}V:WINZ26:E\r\n{two}"),
        format!("{one}{two}{three}V:WINZ26:E\r\n{four}"),
    ];

    let cedro_task = tokio::spawn(async move {
        for (session, answer) in answers.into_iter().enumerate() {
            let (stream, _) = cedro_listener.accept().await.unwrap();
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = BufReader::new(read_half);
            cedro_handshake(&mut reader, &mut write_half).await;
            let mut line = String::new();
            while reader.read_line(&mut line).await.unwrap_or(0) > 0 {
                match line.trim() {
                    "GTC" => write_half
                        .write_all(b"GTC:20261215090000\r\n")
                        .await
                        .unwrap(),
                    "GQT WINZ26 S" => {
                        write_half.write_all(answer.as_bytes()).await.unwrap();
                        write_half.flush().await.unwrap();
                        if session == 0 {
                            tokio::time::sleep(Duration::from_millis(200)).await;
                            break;
                        }
                    }
                    _ => {}
                }
                write_half.flush().await.unwrap();
                line.clear();
            }
            if session == 1 {
                // Keep the second session open until the test ends.
                std::future::pending::<()>().await;
            }
        }
    });

    let opts = BridgeOptions {
        host_addr: host_addr.to_string(),
        token: "tok".into(),
        default_symbols: vec!["WINZ26".into()],
        cedro_config: Some(CedroConfig {
            hosts: vec![cedro_addr.to_string()],
            user: "trader1".into(),
            password: "secret123".into(),
            software_key: "TESTKEY".into(),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(3),
            reader_channel_capacity: DEFAULT_READER_CHANNEL_CAPACITY,
        }),
        missing_credentials_notice: None,
        reconnect_delay: Duration::from_millis(100),
        tapes: Some(TapeDirs {
            dir: tape_dir.clone(),
            old: None,
        }),
    };
    let bridge_task = tokio::spawn(run_bridge(opts));
    let (host_stream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();
    let _hello = read_host_json(&mut h_lines).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_tape", "symbol": "WINZ26", "backfill_count": 1000}),
    )
    .await;

    let ids = |msg: &Value, key: &str| -> Vec<String> {
        msg[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["trade_id"].as_str().unwrap().to_string())
            .collect()
    };
    let mut backfills = Vec::new();
    let mut recovered = Vec::new();
    let mut live = Vec::new();
    while live.len() < 2 {
        let msg = read_host_json(&mut h_lines).await;
        match msg["type"].as_str().unwrap_or("") {
            "tape_backfill" => backfills.push(ids(&msg, "trades")),
            "recovered_trades" => recovered.push(ids(&msg, "trades")),
            "trade" => live.push(msg["trade"]["trade_id"].as_str().unwrap().to_string()),
            _ => {}
        }
    }
    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    let _ = bridge_task.await;
    cedro_task.abort();
    let _ = std::fs::remove_dir_all(&tape_dir);

    assert_eq!(backfills, [vec!["1"]], "the opening alone is a backfill");
    assert_eq!(
        recovered,
        [vec!["3"]],
        "only the missed print, as recovered"
    );
    assert_eq!(live, ["2", "4"]);
}

#[tokio::test]
async fn trades_waiting_together_go_as_one_batch() {
    let tape_dir = std::env::temp_dir().join(format!("cedro-batch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tape_dir);
    let seen = journaled_session(
        &tape_dir,
        "V:WINZ26:A:090001000:131800:120:45:10:1:0:A:0\r\n",
        "V:WINZ26:A:090005000:131805:85:120:5:2:0:V:0\r\n\
         V:WINZ26:A:090005100:131810:85:120:5:3:0:V:0\r\n\
         V:WINZ26:A:090005200:131815:85:120:5:4:0:V:0\r\n",
    )
    .await;
    let _ = std::fs::remove_dir_all(&tape_dir);

    let batch = seen.last().expect("a live message");
    assert_eq!(batch["type"], "trades_batch");
    let ids: Vec<_> = batch["trades"]
        .as_array()
        .expect("trades")
        .iter()
        .map(|t| t["trade_id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, ["2", "3", "4"]);
}

/// Quantick refuses the whole plugin for one setting it cannot offer.
#[test]
fn the_manifest_is_one_quantick_takes() {
    let manifest: quantick_plugin_protocol::PluginManifest =
        toml::from_str(include_str!("../plugin.toml")).expect("plugin.toml reads");
    manifest.validate().expect("plugin.toml is valid");
}
