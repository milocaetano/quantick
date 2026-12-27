//! What the log says when a second `history_start` drops an open page.
//!
//! Alone in its file: tracing caches a callsite's interest process-wide, so
//! another test reaching the same line first could silence it here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use quantick_feed_mt5::{Mt5Event, Mt5Status, ServerConfig, run_bridge_server};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use tokio::sync::mpsc;

const SESSION: &str = r#"{"type":"hello","schema":1,"bridge":"fixture","bridge_version":"0","symbol":"TEST","broker_symbol":"TEST","digits":0,"server_utc_offset_s":0,"history_paging":true}
{"type":"history_start","opening":true}
{"type":"tick","seq":1,"time_ms":1000,"bid":"0","ask":"0","last":"100","volume":1,"flags":56}
{"type":"tick","seq":2,"time_ms":1001,"bid":"0","ask":"0","last":"101","volume":1,"flags":56}
{"type":"history_start","opening":true}
{"type":"history_end","remaining":0}
"#;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

async fn event(rx: &mut mpsc::Receiver<Mt5Event>) -> Mt5Event {
    tokio::time::timeout(Duration::from_secs(15), rx.recv())
        .await
        .expect("event deadline")
        .expect("event channel")
}

#[tokio::test]
async fn a_repeated_history_start_logs_the_page_it_drops() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    // The server task runs on this thread, so the scoped subscriber hears it.
    let _heard = tracing::subscriber::set_default(subscriber);

    let mut config = ServerConfig::new("TEST");
    config.listen_addr = "127.0.0.1:0".into();
    let (tx, mut rx) = mpsc::channel(16);
    let server = tokio::spawn(run_bridge_server(config, tx));
    let Mt5Event::Status(Mt5Status::Waiting { addr }) = event(&mut rx).await else {
        panic!("waiting")
    };
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket.write_all(SESSION.as_bytes()).await.unwrap();
    assert!(matches!(
        event(&mut rx).await,
        Mt5Event::Status(Mt5Status::Connected { .. })
    ));
    assert!(
        matches!(event(&mut rx).await, Mt5Event::OpeningPage { trades, .. } if trades.is_empty())
    );

    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let line = log
        .lines()
        .find(|line| line.contains("a second history_start"))
        .expect("the drop is logged");
    for wanted in ["WARN", "MT5_PROTOCOL_VIOLATION", "trades=1", "opening=true"] {
        assert!(line.contains(wanted), "{wanted} missing: {line}");
    }
    server.abort();
}
