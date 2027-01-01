//! The built plugin, laid out as a plugin folder, starting a fake bridge
//! script: when it starts one and that none outlives it. The fake takes the
//! place of `quantick_plugin_bridge.py` and watches its parent with the real
//! one's `exit_with`. It holds a connection to the test while it lives, so the
//! end of that connection is the end of the process. Needs `python`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use quantick_plugin_protocol::{HostToPluginMsg, PluginToHostMsg};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(30);
/// Longer than the plugin waits before it starts a bridge.
const QUIET: Duration = Duration::from_secs(5);

const HELLO: &str = r#"{"type":"hello","schema":1,"bridge":"fake","bridge_version":"0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":0}"#;

const FAKE: &str = r#"
import importlib.util, json, os, socket, sys, time
spec = importlib.util.spec_from_file_location("real", os.environ["REAL_SCRIPT"])
real = importlib.util.module_from_spec(spec)
spec.loader.exec_module(real)
args = sys.argv[1:]
real.exit_with(int(args[1]))
args = args[2:]
if args[:2] == ["query", "symbols"]:
    print(json.dumps({"symbols": [{"symbol": "WIN$N", "description": "Mini", "tick_size": "5"}]}))
elif args[:2] == ["query", "candles"]:
    print(json.dumps({"interval_ms": 60000, "partial": False,
                      "candles": [[60000, "1", "2", "1", "2", "9"]]}))
else:
    tracker = socket.create_connection(("127.0.0.1", int(os.environ["TRACKER"])))
    tracker.sendall((" ".join(args) + "\n").encode())
    port = int(args[args.index("--port") + 1])
    feed = socket.create_connection(("127.0.0.1", port))
    feed.sendall((os.environ["HELLO"] + "\n").encode())
    time.sleep(600)
"#;

struct Quantick {
    lines: Lines<BufReader<OwnedReadHalf>>,
    write: OwnedWriteHalf,
    plugin: Child,
    tracker: TcpListener,
    folder: PathBuf,
}

impl Drop for Quantick {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Quantick {
    async fn start(name: &str, env: &[(&str, &str)]) -> Self {
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("bridge")).expect("folder");
        std::fs::write(folder.join("bridge/quantick_plugin_bridge.py"), FAKE).expect("fake");
        std::fs::write(folder.join("secret"), "secret").expect("secret");
        let built = Path::new(env!("CARGO_BIN_EXE_quantick-plugin-metatrader"));
        let program = folder.join(built.file_name().expect("a file"));
        std::fs::hard_link(built, &program).expect("link the plugin");
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("bridge/quantick_plugin_bridge.py");
        let host = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let tracker = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = |listener: &TcpListener| listener.local_addr().expect("addr").port().to_string();
        let plugin = Command::new(program)
            .args(["--host", "127.0.0.1", "--port", &port(&host)])
            .arg("--secret-file")
            .arg(folder.join("secret"))
            .env_remove("QUANTICK_PLUGIN_DATA_DIR")
            .env("MT5_LISTEN_ADDR", "127.0.0.1:0")
            .env("REAL_SCRIPT", real)
            .env("TRACKER", port(&tracker))
            .env("HELLO", HELLO)
            .envs(env.iter().copied())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("start the plugin");
        let (stream, _) = timeout(WAIT, host.accept())
            .await
            .expect("in time")
            .expect("dial");
        let (read, write) = stream.into_split();
        let mut quantick = Self {
            lines: BufReader::new(read).lines(),
            write,
            plugin,
            tracker,
            folder,
        };
        quantick
            .until(|m| matches!(m, PluginToHostMsg::Hello { .. }))
            .await;
        quantick
    }

    async fn say(&mut self, message: HostToPluginMsg) {
        let line = serde_json::to_string(&message).expect("encode") + "\n";
        self.write.write_all(line.as_bytes()).await.expect("write");
    }

    async fn until(&mut self, wanted: impl Fn(&PluginToHostMsg) -> bool) -> PluginToHostMsg {
        loop {
            let line = timeout(WAIT, self.lines.next_line())
                .await
                .expect("a frame in time")
                .expect("read")
                .expect("open");
            let message = serde_json::from_str(&line).expect("a protocol frame");
            if wanted(&message) {
                return message;
            }
        }
    }

    async fn subscribe(&mut self) {
        self.say(HostToPluginMsg::SubscribeTape {
            symbol: "WIN$N".to_owned(),
            backfill_count: None,
        })
        .await;
    }

    /// The next bridge started: its arguments, and what ends when it does.
    async fn started(&self) -> (String, BufReader<TcpStream>) {
        let (stream, _) = timeout(WAIT, self.tracker.accept())
            .await
            .expect("a bridge in time")
            .expect("accept");
        let mut bridge = BufReader::new(stream);
        let mut args = String::new();
        bridge.read_line(&mut args).await.expect("its arguments");
        (args, bridge)
    }

    async fn no_bridge(&self) {
        let started = timeout(QUIET, self.tracker.accept()).await;
        assert!(started.is_err(), "a bridge was started");
    }
}

async fn ended(mut bridge: BufReader<TcpStream>) {
    let mut rest = Vec::new();
    // A killed process may reset the connection instead of closing it.
    let _ = timeout(WAIT, bridge.read_to_end(&mut rest))
        .await
        .expect("the bridge still runs");
}

fn connected(message: &PluginToHostMsg) -> bool {
    matches!(message, PluginToHostMsg::SymbolCapabilities { .. })
}

#[tokio::test]
async fn a_subscribed_symbols_bridge_ends_with_the_subscription_and_with_the_plugin() {
    let mut quantick = Quantick::start("lifecycle", &[]).await;
    quantick.subscribe().await;
    let (args, bridge) = quantick.started().await;
    assert!(
        args.starts_with("--symbol WIN$N --host 127.0.0.1 --port "),
        "{args}"
    );
    quantick.until(connected).await;
    quantick
        .say(HostToPluginMsg::UnsubscribeTape {
            symbol: "WIN$N".to_owned(),
        })
        .await;
    ended(bridge).await;

    quantick.subscribe().await;
    let (_, bridge) = quantick.started().await;
    quantick.plugin.kill().await.expect("kill the plugin");
    ended(bridge).await;
}

#[tokio::test]
async fn no_bridge_outlives_a_session_that_says_shutdown() {
    let mut quantick = Quantick::start("shutdown", &[]).await;
    quantick.subscribe().await;
    let (_, bridge) = quantick.started().await;
    quantick.say(HostToPluginMsg::Shutdown).await;
    ended(bridge).await;
}

#[tokio::test]
async fn no_second_bridge_is_started_where_one_is_connected() {
    let mut quantick = Quantick::start("second", &[]).await;
    quantick.subscribe().await;
    let waiting = quantick
        .until(|m| matches!(m, PluginToHostMsg::Notice { headline: Some(h), .. } if h.contains("waiting")))
        .await;
    let PluginToHostMsg::Notice {
        headline: Some(headline),
        ..
    } = waiting
    else {
        unreachable!()
    };
    let addr = headline.rsplit(' ').next().expect("an address");
    let mut own = TcpStream::connect(addr).await.expect("dial the plugin");
    own.write_all(format!("{HELLO}\n").as_bytes())
        .await
        .expect("hello");
    quantick.until(connected).await;
    quantick.no_bridge().await;
    // Once it is gone, the plugin's own takes over.
    drop(own);
    quantick.started().await;
}

#[tokio::test]
async fn no_bridge_is_started_when_turned_off_or_on_a_port_held_by_another() {
    let mut off = Quantick::start("off", &[("MT5_BRIDGE_AUTOSTART", "false")]).await;
    off.subscribe().await;
    off.no_bridge().await;

    let other = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let held = other.local_addr().expect("addr").to_string();
    let mut taken = Quantick::start("taken", &[("MT5_LISTEN_ADDR", &held)]).await;
    taken.subscribe().await;
    taken.no_bridge().await;
}

#[tokio::test]
async fn symbol_search_and_candles_are_answered_by_the_terminal() {
    let mut quantick = Quantick::start("query", &[("MT5_BRIDGE_AUTOSTART", "false")]).await;
    quantick
        .say(HostToPluginMsg::ListSymbols {
            request_id: 1,
            query: Some("win".to_owned()),
        })
        .await;
    let list = quantick
        .until(|m| matches!(m, PluginToHostMsg::SymbolsList { .. }))
        .await;
    assert!(
        matches!(&list, PluginToHostMsg::SymbolsList { symbols, error: None, .. }
            if symbols.len() == 1 && symbols[0].symbol == "WIN$N"),
        "{list:?}"
    );
    quantick
        .say(HostToPluginMsg::FetchOhlcv {
            request_id: 2,
            symbol: "WIN$N".to_owned(),
            interval_ms: 60_000,
            span_ms: 3_600_000,
            before_ms: None,
        })
        .await;
    let history = quantick
        .until(|m| matches!(m, PluginToHostMsg::OhlcvHistory { .. }))
        .await;
    assert!(
        matches!(&history, PluginToHostMsg::OhlcvHistory { request_id: 2, candles, is_last: true, incomplete: false, .. }
            if candles.len() == 1 && candles[0].open_time_ms == 60_000),
        "{history:?}"
    );
}
