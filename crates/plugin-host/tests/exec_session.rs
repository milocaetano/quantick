//! The execution session against a real child process: [`small_plugin`], a test
//! of this same program that acts as a plugin when it is started as one.
//!
//! Every plugin process holds a connection to the test that started it, so the
//! end of that connection proves the end of the process on every platform.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use quantick_plugin_host::exec_session::{EVENT_CAPACITY, OUTGOING_CAPACITY};
use quantick_plugin_host::{
    ExecSession, HostToPluginMsg, LaunchOptions, MAX_LINE_BYTES, PluginManifest, PluginToHostMsg,
    SendRefused, SessionEvent, exec_session,
};
use quantick_sources::plugin::{AccountName, TradeMode};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

/// Longer than any end the session allows a plugin.
const PATIENCE: Duration = Duration::from_secs(20);
/// What the plugin writes down, in its folder.
const RECEIVED: &str = "received.txt";
const SECRET: &str = "secret.txt";
const ARGUMENTS: &str = "arguments.txt";
/// An account the plugin names where it should not.
const LOGIN: &str = "5550123";
/// The request the plugin answers when it is told to end.
const LAST_WORD: u64 = 999;

/// Not a test: the plugin process. It passes at once in a normal run.
#[test]
fn small_plugin() {
    let args: Vec<String> = std::env::args().collect();
    let after = |name: &str| {
        let at = args.iter().position(|arg| arg == name)?;
        args.get(at + 1).cloned()
    };
    let Some(secret_file) = after("--secret-file") else {
        return;
    };
    let mode = after("--").unwrap();
    let alive_port: u16 = after(&mode).unwrap().parse().unwrap();
    let _alive = std::net::TcpStream::connect(("127.0.0.1", alive_port)).unwrap();
    let secret = std::fs::read_to_string(secret_file).unwrap();
    std::fs::write(SECRET, &secret).unwrap();
    if mode == "never_connects" {
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    std::fs::write(ARGUMENTS, args.join("\n")).unwrap();

    let port: u16 = after("--port").unwrap().parse().unwrap();
    let mut host = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut say = |line: String| host.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut hello = json!({
        "type": "hello", "protocol": 1, "plugin_id": plugin_id(alive_port), "version": "0.1.0",
        "secret": secret,
        "execution": {
            "version": 1, "venue": "Test", "stops": "limit", "linked_exits": true,
            "flatten_cancels": "own"
        }
    });
    match mode.as_str() {
        "wrong_id" => hello["plugin_id"] = json!("other-plugin"),
        "wrong_secret" => hello["secret"] = json!("0".repeat(64)),
        "no_execution" => hello["execution"] = json!(null),
        "wrong_version" => hello["execution"]["version"] = json!(2),
        "unreadable_hello" => hello["protocol"] = json!(LOGIN),
        "account_first" => {
            say(json!({"type": "exec_link", "up": true, "sentence": LOGIN}).to_string())
        }
        _ => {}
    }
    say(hello.to_string());
    match mode.as_str() {
        "deaf" => {
            std::thread::sleep(Duration::from_secs(60));
            return;
        }
        "oversized" => {
            say("x".repeat(MAX_LINE_BYTES + 100));
            say(json!({"type": "order_after_the_hole"}).to_string());
        }
        "bad_lines" => {
            say(json!({"type": "exec_account", "login": LOGIN}).to_string());
            say(json!({"type": "quote_reference", "symbol": "X", "last": 168050.5}).to_string());
            say(json!({"type": "quote_reference", "symbol": "X", "last": "0"}).to_string());
            say(hello.to_string());
            say(json!({"type": "exec_later", "login": LOGIN}).to_string());
            // No type to name: an account in its place, a long word, a cut line.
            say(json!({"type": LOGIN}).to_string());
            say(json!({"type": "a".repeat(33)}).to_string());
            say(r#"{"type": "exec_account", "login": "#.to_owned());
            say(json!({"type": "quote_reference", "symbol": "X", "last": "168050"}).to_string());
        }
        _ => {}
    }

    let mut received = std::fs::File::create(RECEIVED).unwrap();
    for line in BufReader::new(host.try_clone().unwrap()).lines() {
        let Ok(line) = line else { return };
        writeln!(received, "{line}").unwrap();
        let msg: serde_json::Value = serde_json::from_str(&line).unwrap();
        let answer = match msg["type"].as_str().unwrap() {
            "ping" if mode == "flood" => continue,
            "exec_watch" if mode == "flood" => {
                for seq in 0..EVENT_CAPACITY + 1_000 {
                    let pong = json!({"type": "pong", "seq": seq});
                    if host.write_all(format!("{pong}\n").as_bytes()).is_err() {
                        return;
                    }
                }
                continue;
            }
            "ping" => json!({"type": "pong", "seq": msg["seq"]}),
            "order_cancel" => {
                json!({"type": "request_result", "request": msg["request"], "ok": true})
            }
            "exec_watch" if mode == "dies" => return,
            "shutdown" => {
                let last = json!({"type": "request_result", "request": LAST_WORD, "ok": true});
                let _ = host.write_all(format!("{last}\n").as_bytes());
                return;
            }
            _ => continue,
        };
        if host.write_all(format!("{answer}\n").as_bytes()).is_err() {
            return;
        }
    }
}

/// Another for each [`Bench`]: a start waits for earlier processes of its plugin.
fn plugin_id(alive_port: u16) -> String {
    format!("small-plugin-{alive_port}")
}

fn manifest(mode: &str, alive_port: u16) -> PluginManifest {
    let program = std::env::current_exe().unwrap();
    let mut command = vec![program.to_str().unwrap().to_owned()];
    // The test harness reads what follows `--` as names of tests.
    command.extend(["small_plugin", "--exact", "--nocapture", "--", mode].map(str::to_owned));
    command.push(alive_port.to_string());
    serde_json::from_value(json!({
        "schema": 1, "id": plugin_id(alive_port), "name": "Small Plugin", "short_name": "SML", "chip": "S",
        "version": "0.1.0", "capabilities": ["execution"], "command": command
    }))
    .unwrap()
}

/// A folder of one test, removed with it. Cargo's own folder for tests holds it:
/// a feed crate links no test helper.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "exec-session-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        // What an earlier process of the same number may have left.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One plugin folder and the sessions started in it.
struct Bench {
    dir: Folder,
    alive: TcpListener,
}

impl Bench {
    async fn new() -> Self {
        Self {
            dir: Folder::new(),
            alive: TcpListener::bind(("127.0.0.1", 0)).await.unwrap(),
        }
    }

    fn manifest(&self, mode: &str) -> PluginManifest {
        manifest(mode, self.alive.local_addr().unwrap().port())
    }

    fn start(&self, mode: &str) -> (ExecSession, JoinHandle<()>) {
        self.start_with(self.manifest(mode), LaunchOptions::default())
    }

    fn start_with(
        &self,
        manifest: PluginManifest,
        options: LaunchOptions,
    ) -> (ExecSession, JoinHandle<()>) {
        let (session, work) = exec_session(manifest, self.dir.0.clone(), options);
        (session, tokio::spawn(work))
    }

    /// The connection a started process holds until it ends.
    async fn process(&self) -> TcpStream {
        let accepted = timeout(PATIENCE, self.alive.accept()).await;
        accepted.expect("a process starts").unwrap().0
    }

    async fn assert_no_process(&self, row: &str) {
        let started = timeout(Duration::from_millis(300), self.alive.accept()).await;
        assert!(started.is_err(), "{row}: a process started");
    }

    /// The cancels the plugin read, by request number.
    fn cancels(&self) -> Vec<u64> {
        received(&self.dir.0)
            .iter()
            .filter(|msg| msg["type"] == "order_cancel")
            .map(|msg| msg["request"].as_u64().unwrap())
            .collect()
    }
}

fn received(dir: &Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(dir.join(RECEIVED)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

async fn assert_gone(mut process: TcpStream, row: &str) {
    let end = timeout(PATIENCE, process.read(&mut [0; 1])).await;
    let end = end.unwrap_or_else(|_| panic!("{row}: the process is still there"));
    assert!(matches!(end, Ok(0) | Err(_)), "{row}: {end:?}");
}

async fn next(session: &mut ExecSession) -> SessionEvent {
    let waited = timeout(PATIENCE, async {
        loop {
            match session.poll() {
                Some(event) => return event,
                None => sleep(Duration::from_millis(5)).await,
            }
        }
    });
    waited.await.expect("an event arrives")
}

async fn connected(session: &mut ExecSession) -> u64 {
    match next(session).await {
        SessionEvent::Connected { session, .. } => session,
        other => panic!("expected a connection, got {other:?}"),
    }
}

/// Everything up to the end, and its reason. The end is reported once.
async fn until_end(session: &mut ExecSession) -> (Vec<SessionEvent>, String) {
    let mut events = Vec::new();
    loop {
        match next(session).await {
            SessionEvent::Disconnected { reason, .. } => {
                assert_eq!(session.poll(), None, "the end is the last event");
                return (events, reason);
            }
            event => events.push(event),
        }
    }
}

async fn next_result(session: &mut ExecSession) -> u64 {
    loop {
        match next(session).await {
            SessionEvent::Message(PluginToHostMsg::RequestResult { request, .. }) => {
                return request;
            }
            SessionEvent::Message(PluginToHostMsg::Pong { .. }) => {}
            other => panic!("expected a result, got {other:?}"),
        }
    }
}

fn account() -> AccountName {
    AccountName {
        login: 100_200,
        server: "example-server".to_owned(),
        trade_mode: TradeMode::Demo,
    }
}

fn cancel(request: u64) -> HostToPluginMsg {
    HostToPluginMsg::OrderCancel {
        account: account(),
        request,
        id: format!("t-{request}"),
    }
}

fn watch() -> HostToPluginMsg {
    HostToPluginMsg::ExecWatch {
        symbol: "X".to_owned(),
    }
}

#[tokio::test]
async fn messages_keep_their_order_both_ways() {
    let bench = Bench::new().await;
    let (mut session, work) = bench.start("answers");
    let number = connected(&mut session).await;
    let expected: Vec<u64> = (1..=200).collect();
    for request in &expected {
        session.send(number, cancel(*request)).unwrap();
    }
    let mut results = Vec::new();
    for _ in &expected {
        results.push(next_result(&mut session).await);
    }
    assert_eq!(results, expected, "from the plugin");
    assert_eq!(bench.cancels(), expected, "to the plugin");
    drop(session);
    timeout(PATIENCE, work).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_flatten_queued_just_before_the_drop_reaches_the_plugin() {
    let bench = Bench::new().await;
    let (mut session, work) = bench.start("answers");
    let number = connected(&mut session).await;
    session.send(number, cancel(1)).unwrap();
    let flatten = HostToPluginMsg::Flatten {
        account: account(),
        request: 2,
        symbol: "X".to_owned(),
    };
    session.send(number, flatten).unwrap();
    drop(session);
    timeout(PATIENCE, work).await.unwrap().unwrap();
    let all = received(&bench.dir.0);
    let types: Vec<&str> = all
        .iter()
        .map(|msg| msg["type"].as_str().unwrap())
        .filter(|kind| *kind != "ping")
        .collect();
    assert_eq!(types, ["order_cancel", "flatten", "shutdown"]);
}

#[tokio::test]
async fn a_message_for_an_ended_session_never_reaches_the_next_one() {
    let first = Bench::new().await;
    let (mut ended, _work) = first.start("dies");
    let old = connected(&mut ended).await;
    // The plugin ends at the first message, with the others behind it.
    ended.send(old, watch()).unwrap();
    for request in 1..=50 {
        ended.send(old, cancel(request)).unwrap();
    }
    let (events, _) = until_end(&mut ended).await;
    let answered = |event: &SessionEvent| {
        matches!(
            event,
            SessionEvent::Message(PluginToHostMsg::RequestResult { .. })
        )
    };
    assert!(!events.iter().any(answered), "{events:?}");

    let second = Bench::new().await;
    let (mut session, work) = second.start("answers");
    let new = connected(&mut session).await;
    assert_ne!(old, new);
    assert_eq!(session.send(old, cancel(51)), Err(SendRefused::Ended));
    assert_eq!(ended.send(old, cancel(52)), Err(SendRefused::Ended));
    assert_eq!(ended.send(new, cancel(53)), Err(SendRefused::Ended));
    session.send(new, cancel(54)).unwrap();
    assert_eq!(next_result(&mut session).await, 54);
    drop(session);
    timeout(PATIENCE, work).await.unwrap().unwrap();
    assert_eq!(second.cancels(), [54_u64]);
}

#[tokio::test]
async fn a_full_channel_to_the_plugin_ends_the_session() {
    let bench = Bench::new().await;
    let (mut session, _work) = bench.start("answers");
    let process = bench.process().await;
    let number = connected(&mut session).await;
    // This test and the session share one thread, so nothing is read meanwhile.
    for request in 0..OUTGOING_CAPACITY as u64 {
        session.send(number, cancel(request)).unwrap();
    }
    assert_eq!(session.send(number, cancel(900)), Err(SendRefused::Full));
    assert_eq!(session.send(number, cancel(901)), Err(SendRefused::Ended));
    let (events, reason) = until_end(&mut session).await;
    assert!(reason.contains("full"), "{reason}");
    let last_word = |event: &SessionEvent| {
        matches!(
            event,
            SessionEvent::Message(PluginToHostMsg::RequestResult {
                request: LAST_WORD,
                ..
            })
        )
    };
    assert!(
        events.iter().any(last_word),
        "said while ending: {events:?}"
    );
    assert_gone(process, "full channel").await;
    assert!(bench.cancels().is_empty(), "what waited is not sent late");
}

#[tokio::test]
async fn a_full_channel_from_the_plugin_ends_the_session() {
    let bench = Bench::new().await;
    let (mut session, work) = bench.start("flood");
    let number = connected(&mut session).await;
    session.send(number, watch()).unwrap();
    // Nobody polls until the session has ended by itself.
    timeout(PATIENCE, work).await.unwrap().unwrap();
    let (events, reason) = until_end(&mut session).await;
    assert!(reason.contains("full"), "{reason}");
    let expected: Vec<SessionEvent> = (0..EVENT_CAPACITY as u64)
        .map(|seq| SessionEvent::Message(PluginToHostMsg::Pong { seq }))
        .collect();
    assert!(events == expected, "all before the end, none skipped");
}

#[tokio::test]
async fn a_start_that_fails_a_check_says_why_and_leaves_no_process() {
    for (mode, why) in [
        ("wrong_id", "another id"),
        ("wrong_secret", "secret verification"),
        ("no_execution", "no execution in its hello"),
        ("wrong_version", "unsupported execution version 2"),
        ("unreadable_hello", "no message of the protocol"),
        ("account_first", "hello first"),
        ("never_connects", "timed out waiting"),
    ] {
        let bench = Bench::new().await;
        let (mut session, _work) = bench.start(mode);
        let process = bench.process().await;
        let (events, reason) = until_end(&mut session).await;
        assert!(events.is_empty(), "{mode}: {events:?}");
        assert!(reason.contains(why), "{mode}: {reason}");
        let secret = std::fs::read_to_string(bench.dir.0.join(SECRET)).unwrap();
        assert!(!reason.contains(&secret), "{mode}: tells the secret");
        assert!(!reason.contains(LOGIN), "{mode}: tells the login");
        assert_gone(process, mode).await;
    }
}

#[tokio::test]
async fn a_launch_that_fails_a_check_starts_no_process() {
    let bench = Bench::new().await;
    let good = bench.manifest("answers");
    let mut no_capability = good.clone();
    no_capability.capabilities = vec![quantick_plugin_host::PluginCapabilityKind::MarketData];
    let mut from_path = good.clone();
    from_path.command[0] = "not-in-the-folder".to_owned();
    let mut bare_name = good.clone();
    bare_name.command[0] = bench.dir.0.join("bare").to_str().unwrap().to_owned();
    // Asked for `bare`, Windows would start `bare.exe`, another file.
    let bare_why = if cfg!(windows) {
        "cannot be checked"
    } else {
        "could not read"
    };
    let hash = |hash: &str| LaunchOptions {
        binary_sha256: Some(hash.to_owned()),
        ..LaunchOptions::default()
    };
    let wrong = "0".repeat(64);
    for (row, manifest, options, why) in [
        ("hash", good, hash(&wrong), "expected SHA-256"),
        ("path", from_path, hash(&wrong), "cannot be checked"),
        ("bare name", bare_name, hash(&wrong), bare_why),
        (
            "capability",
            no_capability,
            LaunchOptions::default(),
            "in its manifest",
        ),
    ] {
        let (mut session, _work) = bench.start_with(manifest, options);
        let (events, reason) = until_end(&mut session).await;
        assert!(events.is_empty(), "{row}: {events:?}");
        assert!(reason.contains(why), "{row}: {reason}");
        bench.assert_no_process(row).await;
    }
}

#[tokio::test]
async fn the_right_hash_starts_the_plugin_with_its_settings_file() {
    let bench = Bench::new().await;
    let settings = bench.dir.0.join("mine.toml");
    std::fs::write(&settings, "").unwrap();
    let program = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let options = LaunchOptions {
        config: Some(settings.clone()),
        binary_sha256: Some(format!("{:X}", Sha256::digest(&program))),
    };
    let (mut session, _work) = bench.start_with(bench.manifest("answers"), options);
    connected(&mut session).await;
    let arguments = std::fs::read_to_string(bench.dir.0.join(ARGUMENTS)).unwrap();
    let expected = format!("--config\n{}", settings.display());
    assert!(arguments.ends_with(&expected), "{arguments}");
}

#[tokio::test]
async fn dropping_a_session_leaves_no_process() {
    for (mode, connects) in [("answers", true), ("deaf", true), ("never_connects", false)] {
        // The caller's end first, then the work itself.
        for drop_work in [false, true] {
            let row = format!("{mode}, work dropped: {drop_work}");
            let bench = Bench::new().await;
            let (mut session, work) = bench.start(mode);
            let process = bench.process().await;
            if connects {
                connected(&mut session).await;
            }
            if drop_work {
                work.abort();
                let (_, reason) = until_end(&mut session).await;
                assert!(reason.contains("stopped"), "{row}: {reason}");
            } else {
                drop(session);
                timeout(PATIENCE, work).await.expect(&row).unwrap();
            }
            assert_gone(process, &row).await;
        }
    }
}

#[tokio::test]
async fn a_refused_line_is_reported_without_its_content_and_the_session_goes_on() {
    let bench = Bench::new().await;
    let (mut session, _work) = bench.start("bad_lines");
    let number = connected(&mut session).await;
    let secret = std::fs::read_to_string(bench.dir.0.join(SECRET)).unwrap();
    for kind in [
        Some("exec_account"),
        Some("quote_reference"),
        Some("quote_reference"),
        Some("hello"),
        Some("exec_later"),
        None,
        None,
        None,
    ] {
        let SessionEvent::Refused { kind: named, why } = next(&mut session).await else {
            panic!("{kind:?}: not refused");
        };
        assert_eq!(named.as_deref(), kind, "{why}");
        for content in [LOGIN, "168050", &secret] {
            assert!(!why.contains(content), "{kind:?}: {why}");
        }
    }
    let quote = next(&mut session).await;
    assert!(
        matches!(
            quote,
            SessionEvent::Message(PluginToHostMsg::QuoteReference { .. })
        ),
        "{quote:?}"
    );
    session.send(number, cancel(1)).unwrap();
    assert_eq!(next_result(&mut session).await, 1);
}

#[tokio::test]
async fn a_line_too_long_ends_the_session_and_nothing_after_it_is_reported() {
    let bench = Bench::new().await;
    let (mut session, _work) = bench.start("oversized");
    connected(&mut session).await;
    let (events, reason) = until_end(&mut session).await;
    assert!(reason.contains("byte limit"), "{reason}");
    assert!(events.is_empty(), "{events:?}");
}

#[tokio::test]
async fn an_idle_session_pings_every_two_seconds() {
    let bench = Bench::new().await;
    let (mut session, _work) = bench.start("answers");
    connected(&mut session).await;
    let pong = |seq| SessionEvent::Message(PluginToHostMsg::Pong { seq });
    assert_eq!(next(&mut session).await, pong(1));
    let first = Instant::now();
    assert_eq!(next(&mut session).await, pong(2));
    assert!(
        first.elapsed() > Duration::from_secs(1),
        "{:?}",
        first.elapsed()
    );
}
