//! The log line for added symbols whose feed is nowhere. Alone in its
//! process, for the reason `asset_key_move_log.rs` gives.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

mod plugin_launch;

/// Every log line written while it is the subscriber's writer.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn additions_for_an_absent_feed_are_logged_once_and_those_of_a_plugin_are_not() {
    let home = plugin_launch::home(
        "unknown-feed-log",
        "example-tape = [\"AAAH9\"]\ngone-feed = [\"CCCH9\"]",
    );
    let log = Capture::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, || plugin_launch::launch(&home, ""));
    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let lines = logged.matches("SYMBOL_CATALOG_UNKNOWN_FEED").count();
    assert_eq!(lines, 1, "{logged}");
    assert!(logged.contains("feed=gone-feed"), "{logged}");
    assert!(!logged.contains("feed=example-tape"), "{logged}");
}
