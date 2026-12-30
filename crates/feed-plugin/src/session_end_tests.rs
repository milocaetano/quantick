//! Sessions whose process ends late or never.

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use quantick_sources::plugin::{FlattenCancels, PluginExecution, StopStyle};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{sleep, timeout};

use crate::exec_session::{ExecSession, SessionEvent, open, session_over};
use crate::process_end::may_still_run;
use crate::process_end::process_end_tests::Stuck;
use crate::supervisor::{LaunchOptions, SessionTransport, SupervisedProcess};
use crate::{PluginError, PluginManifest, PluginSessionHub};

const PATIENCE: Duration = Duration::from_secs(20);
/// Longer than any test waits.
const LONG: Duration = Duration::from_secs(60);
const SHORT: Duration = Duration::from_millis(30);

/// Both ends of a connection to a plugin of this test.
async fn connection() -> (TcpStream, SessionTransport) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let at = listener.local_addr().expect("address");
    let plugin = TcpStream::connect(at).await.expect("connect");
    let (host, _) = listener.accept().await.expect("accept");
    (plugin, SessionTransport::from_stream(host))
}

async fn next(session: &mut ExecSession) -> SessionEvent {
    let waited = timeout(PATIENCE, async {
        loop {
            match session.poll() {
                Some(event) => return event,
                None => sleep(Duration::from_millis(2)).await,
            }
        }
    });
    waited.await.expect("an event arrives")
}

/// A connected session of `process`, which may take `grace` to end by itself
/// and `limit` to end when killed. The plugin then closes the connection.
async fn ending(
    id: &'static str,
    process: &Stuck,
    grace: Duration,
    limit: Duration,
) -> ExecSession {
    let (plugin, transport) = connection().await;
    let execution = PluginExecution {
        version: 1,
        venue: "Test".to_owned(),
        stops: StopStyle::Limit,
        linked_exits: true,
        flatten_cancels: FlattenCancels::Own,
    };
    let process = SupervisedProcess::of(id, Box::new(process.clone()), grace, limit);
    let open = async move { Ok((execution, transport, process)) };
    let (mut session, work) = session_over(id.to_owned(), open);
    tokio::spawn(work);
    let first = next(&mut session).await;
    assert!(matches!(first, SessionEvent::Connected { .. }), "{first:?}");
    drop(plugin);
    session
}

#[tokio::test]
async fn the_end_is_reported_only_after_the_process_is_gone() {
    let process = Stuck::default();
    let mut session = ending("waits-for-the-end", &process, LONG, LONG).await;
    while !process.looked_at.load(SeqCst) {
        sleep(Duration::from_millis(2)).await;
    }
    sleep(SHORT).await;
    assert_eq!(session.poll(), None, "the process is still there");
    process.gone.store(true, SeqCst);
    let end = next(&mut session).await;
    let gone = matches!(
        end,
        SessionEvent::Disconnected {
            process_gone: true,
            ..
        }
    );
    assert!(gone, "{end:?}");
}

#[tokio::test]
async fn a_process_that_does_not_end_is_reported_and_nothing_starts_beside_it() {
    let id = "never-ends";
    let process = Stuck::default();
    let mut session = ending(id, &process, SHORT, SHORT).await;
    let end = next(&mut session).await;
    let stuck = matches!(
        end,
        SessionEvent::Disconnected {
            process_gone: false,
            ..
        }
    );
    assert!(stuck, "{end:?}");
    assert!(process.killed.load(SeqCst));

    // Its program cannot be checked, so the reason shows whether a start was tried.
    let options = || LaunchOptions {
        binary_sha256: Some("0".repeat(64)),
        ..LaunchOptions::default()
    };
    let manifest: PluginManifest = serde_json::from_value(serde_json::json!({
        "schema": 1, "id": id, "name": "Test", "short_name": "TST", "chip": "T",
        "version": "0.1.0", "capabilities": ["execution"], "command": ["no-such-program"]
    }))
    .expect("a manifest");
    for (process_ended, why) in [(false, "may still be running"), (true, "cannot be checked")] {
        process.gone.store(process_ended, SeqCst);
        let (manifest, options) = (manifest.clone(), options());
        let start = async move { open(&manifest, "unused".as_ref(), &options, SHORT).await };
        let (mut session, work) = session_over(id.to_owned(), start);
        tokio::spawn(work);
        match next(&mut session).await {
            SessionEvent::Disconnected {
                reason,
                process_gone,
                ..
            } => {
                assert!(reason.contains(why), "{reason}");
                assert_eq!(process_gone, process_ended, "{reason}");
            }
            other => panic!("{why}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn work_dropped_while_it_waits_leaves_its_process_in_mind() {
    let id = "work-dropped";
    let process = Stuck::default();
    let mut ending = SupervisedProcess::of(id, Box::new(process.clone()), LONG, LONG);
    let dropped = timeout(SHORT, async move { ending.wait_or_kill().await }).await;
    assert!(dropped.is_err(), "it was still waiting");
    assert!(process.killed.load(SeqCst));
    assert!(may_still_run(id));
    process.gone.store(true, SeqCst);
    assert!(!may_still_run(id));
}

#[tokio::test]
async fn a_failed_start_says_when_its_process_may_still_run() {
    let id = "failed-start";
    let failure = || PluginError::ConnectTimeout {
        plugin_id: id.to_owned(),
        port: 1,
    };
    let process = Stuck::default();
    let failed = |limit| {
        SupervisedProcess::of(id, Box::new(process.clone()), LONG, limit).failed_start(failure())
    };
    let stuck = failed(SHORT).await.to_string();
    assert!(stuck.contains("timed out waiting"), "{stuck}");
    assert!(stuck.contains("may still be running"), "{stuck}");
    assert!(may_still_run(id));
    process.gone.store(true, SeqCst);
    assert_eq!(failed(LONG).await.to_string(), failure().to_string());
}

/// The last tab closes, or the plugin closes the connection.
#[tokio::test]
async fn a_market_data_session_ends_though_its_process_does_not() {
    for (id, plugin_closes) in [("hub-last-tab", false), ("hub-plugin-closes", true)] {
        let process = Stuck::default();
        let (plugin, transport) = connection().await;
        let hello = crate::PluginHello {
            plugin_id: id.to_owned(),
            version: "0.1.0".to_owned(),
            data_mode: crate::PluginDataMode::Realtime,
            capabilities: crate::PluginCapabilitiesWire::default(),
            execution: None,
        };
        let supervised = SupervisedProcess::of(id, Box::new(process.clone()), SHORT, SHORT);
        let hub = PluginSessionHub::from_transport(hello, transport, Some(supervised));
        let tab = hub.subscribe("X", None).expect("subscribed");
        let _stays = if plugin_closes {
            drop(plugin);
            (None, Some(tab))
        } else {
            drop(tab);
            (Some(plugin), None)
        };
        let ended = async {
            while !(hub.is_closed() && may_still_run(id)) {
                sleep(Duration::from_millis(2)).await;
            }
        };
        let ended = timeout(PATIENCE, ended).await;
        ended.unwrap_or_else(|_| panic!("{id}: open, or its process forgotten"));
        assert!(process.killed.load(SeqCst), "{id}");
        process.gone.store(true, SeqCst);
        assert!(!may_still_run(id), "{id}");
    }
}
