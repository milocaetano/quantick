//! End-to-end integration tests with local mock Cedro Crystal PRO TCP servers and a local mock
//! Quantick Host TCP listener.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use quantick_plugin_cedro::cedro_client::{CedroConfig, DEFAULT_READER_CHANNEL_CAPACITY};
use quantick_plugin_cedro::plugin_wire::{BridgeOptions, run_bridge};

async fn cedro_handshake(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: &mut tokio::net::tcp::OwnedWriteHalf,
) {
    writer.write_all(b"Software Key:\r\n").await.unwrap();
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

#[tokio::test]
async fn end_to_end_handshake_trades_book_candles_quotes_and_quit() {
    let cedro_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cedro_addr = cedro_listener.local_addr().unwrap();

    let host_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host_addr = host_listener.local_addr().unwrap();

    let saw_quit = Arc::new(AtomicBool::new(false));
    let saw_quit_srv = Arc::clone(&saw_quit);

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
                    .write_all(b"T:WINFUT:090001:1:20260415:13:131500:14:131800:110:5:96:RT!\r\n")
                    .await
                    .unwrap();
                write_half
                    .write_all(b"T:WINFUT:090002:11:132100:12:131400!\r\n")
                    .await
                    .unwrap();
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
            } else if cmd == "SAB WINFUT" {
                write_half
                    .write_all(b"Z:WINFUT:A:0:A:131800:20:4:15040900\r\n")
                    .await
                    .unwrap();
                write_half
                    .write_all(b"Z:WINFUT:A:0:V:131805:15:3:15040900\r\n")
                    .await
                    .unwrap();
                write_half.write_all(b"Z:WINFUT:E\r\n").await.unwrap();
                // Post-snapshot update and deletion.
                write_half
                    .write_all(b"Z:WINFUT:U:0:V:131805:25:5:15040901\r\n")
                    .await
                    .unwrap();
                write_half.write_all(b"Z:WINFUT:D:1:A:0\r\n").await.unwrap();
            } else if cmd.starts_with("GCH WINFUT N ") {
                let parts: Vec<&str> = cmd.split_whitespace().collect();
                let req_id = parts[3];
                assert!(req_id.len() <= 14);
                let candle_line = format!(
                    "H:WINFUT:{req_id}:131900:131800:131950:131780:131500:420:1500:197850000:202604150905:0\r\n"
                );
                let end_line = format!("H:WINFUT:{req_id}:E\r\n");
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
    };

    let bridge_task = tokio::spawn(run_bridge(opts));

    let (host_stream, _): (TcpStream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();

    // 1. Verify `hello` is the first line.
    let hello = read_host_json(&mut h_lines).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["schema"], 1);
    assert_eq!(hello["plugin_id"], "cedro-crystal");
    assert_eq!(hello["token"], "aabbccdd");
    assert_eq!(hello["capabilities"]["book_capture"], true);
    assert_eq!(hello["capabilities"]["ohlcv_history"], true);
    assert_eq!(hello["capabilities"]["history_paging"], false);

    // 2. Verify ping/pong, list_symbols, load_older.
    write_host_json(&mut h_write, json!({"type": "ping", "id": "p1"})).await;
    let pong = read_host_json(&mut h_lines).await;
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["id"], "p1");

    write_host_json(&mut h_write, json!({"type": "list_symbols"})).await;
    let symbols = read_host_json(&mut h_lines).await;
    assert_eq!(symbols["type"], "symbols_list");
    assert_eq!(symbols["symbols"][0], "WINFUT");

    write_host_json(
        &mut h_write,
        json!({"type": "load_older", "symbol": "WINFUT", "request_id": "old1"}),
    )
    .await;
    let prepended = read_host_json(&mut h_lines).await;
    assert_eq!(prepended["type"], "history_prepended");
    assert_eq!(prepended["has_more"], false);

    // 3. Subscribe tape (also subscribes SQT) and verify quote merge + tape_backfill + live trade.
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_tape", "symbol": "WINFUT"}),
    )
    .await;

    let mut saw_merged_quote = false;
    let mut saw_backfill = false;
    let mut saw_live_trade = false;
    while !(saw_merged_quote && saw_backfill && saw_live_trade) {
        let msg = read_host_json(&mut h_lines).await;
        match msg["type"].as_str().unwrap_or("") {
            "quote_reference" => {
                if msg["high"] == "132100" {
                    // Must retain fields from first SQT message!
                    assert_eq!(msg["prev_close"], "131500");
                    assert_eq!(msg["open"], "131800");
                    assert_eq!(msg["low"], "131400");
                    assert_eq!(msg["tick_size"], "5");
                    assert_eq!(msg["data_mode"], "realtime");
                    saw_merged_quote = true;
                }
            }
            "tape_backfill" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert_eq!(msg["trades"].as_array().unwrap().len(), 1);
                assert_eq!(msg["trades"][0]["price"], "131800");
                assert_eq!(msg["trades"][0]["aggressor"], "buy");
                saw_backfill = true;
            }
            "trade" => {
                assert_eq!(msg["symbol"], "WINFUT");
                assert_eq!(msg["price"], "131805");
                assert_eq!(msg["qty"], "5");
                assert_eq!(msg["aggressor"], "sell");
                saw_live_trade = true;
            }
            _ => {}
        }
    }

    // 4. Subscribe book and verify snapshot + update delta + delete-to-zero delta.
    write_host_json(
        &mut h_write,
        json!({"type": "subscribe_book", "symbol": "WINFUT"}),
    )
    .await;

    let snap = read_host_json(&mut h_lines).await;
    assert_eq!(snap["type"], "book_snapshot");
    assert_eq!(snap["bids"], json!([["131800", "20"]]));
    assert_eq!(snap["asks"], json!([["131805", "15"]]));

    let delta_u = read_host_json(&mut h_lines).await;
    assert_eq!(delta_u["type"], "book_delta");
    assert_eq!(delta_u["asks"], json!([["131805", "25"]]));

    let delta_d = read_host_json(&mut h_lines).await;
    assert_eq!(delta_d["type"], "book_delta");
    assert_eq!(delta_d["bids"], json!([["131800", "0"]]));

    // 5. Fetch historical candles (`GCH`) and verify `ohlcv_history`.
    write_host_json(
        &mut h_write,
        json!({
            "type": "fetch_ohlcv",
            "symbol": "WINFUT",
            "interval": "5m",
            "request_id": "req_candles_very_long_id_12345",
            "count": 100
        }),
    )
    .await;

    let hist = read_host_json(&mut h_lines).await;
    assert_eq!(hist["type"], "ohlcv_history");
    assert_eq!(hist["symbol"], "WINFUT");
    assert_eq!(hist["request_id"], "req_candles_very_long_id_12345");
    assert_eq!(hist["is_last"], true);
    assert_eq!(hist["candles"].as_array().unwrap().len(), 1);
    assert_eq!(hist["candles"][0]["open"], "131800");
    assert_eq!(hist["candles"][0]["close"], "131900");

    // 6. Send shutdown and verify Cedro receives `QUIT`.
    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    cedro_task.await.unwrap();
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
    };

    let bridge_task = tokio::spawn(run_bridge(opts));

    let (host_stream, _) = host_listener.accept().await.unwrap();
    let (h_read, mut h_write) = host_stream.into_split();
    let mut h_lines = BufReader::new(h_read).lines();

    let _hello = read_host_json(&mut h_lines).await;
    let notice = read_host_json(&mut h_lines).await;
    assert_eq!(notice["type"], "notice");
    assert_eq!(notice["level"], "attention");
    assert!(notice["message"].as_str().unwrap().contains("E:6"));

    // Wait longer than several reconnect intervals and confirm we NEVER reconnected.
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert_eq!(
        connect_count.load(Ordering::SeqCst),
        1,
        "Plugin must NOT auto-reconnect after E:6"
    );

    // Host control loop still responds cleanly while locked out.
    write_host_json(&mut h_write, json!({"type": "ping", "id": "alive"})).await;
    let pong = read_host_json(&mut h_lines).await;
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["id"], "alive");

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
            assert_eq!(msg["price"], "132000");
            assert_eq!(msg["qty"], "3");
            assert_eq!(msg["aggressor"], "buy");
            break;
        }
    }

    write_host_json(&mut h_write, json!({"type": "shutdown"})).await;
    bridge_task.await.unwrap().unwrap();
    t1.await.unwrap();
    t2.await.unwrap();
    assert!(saw_quit_srv2.load(Ordering::SeqCst));
}
