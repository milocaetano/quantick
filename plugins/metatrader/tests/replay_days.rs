//! The built plugin, laid out as a plugin folder, downloading a day from a fake
//! terminal: what it writes and says is what the built-in download writes and
//! says, and a cancel leaves nothing running. Needs `python`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt as _;
use tokio::net::TcpListener;
use tokio::process::Command;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(30);

/// The `MetaTrader5` package as far as the export calls it. With `TRACKER` set
/// it holds a connection there and never finishes attaching.
const TERMINAL: &str = r#"
import os, socket, time
from types import SimpleNamespace

COPY_TICKS_TRADE, TIMEFRAME_M1, TIMEFRAME_D1 = 2, 1, 16408
DAY = 1786492800  # 2026-08-12 00:00:00

def initialize(path):
    if "TRACKER" in os.environ:
        held = socket.create_connection(("127.0.0.1", int(os.environ["TRACKER"])))
        held.sendall(b"attached")
        time.sleep(600)
    return True

def shutdown(): pass
def last_error(): return (1, "no error")
def symbol_info(symbol): return SimpleNamespace(digits=0)
def symbol_select(symbol, on): return True

def copy_ticks_range(symbol, start, end, flags):
    return [{"time_msc": (DAY + 32400 + i) * 1000 + i, "last": 130000 + 5 * (i % 3),
             "bid": 129995, "ask": 130005, "volume": 2.0, "volume_real": 0.0,
             "flags": 32 if i % 2 else 64} for i in range(20)]

def copy_rates_range(symbol, frame, since, until):
    return [{"time": DAY - day * 86400 + 32400, "open": 1, "high": 3, "low": 1,
             "close": 2, "real_volume": 7, "tick_volume": 9, } for day in (2, 1)]
"#;

/// A plugin folder and the fake package, removed with it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        // One kind of separator, as the script says its paths.
        let folder: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{name}-{}", std::process::id()))
            .components()
            .collect();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        for part in ["bridge", "tools"] {
            std::fs::create_dir_all(folder.join(part)).expect("folder");
            for entry in std::fs::read_dir(source.join(part)).expect("scripts") {
                let path = entry.expect("entry").path();
                if path.extension().is_some_and(|ext| ext == "py") {
                    let to = folder.join(part).join(path.file_name().expect("a file"));
                    std::fs::copy(&path, to).expect("copy");
                }
            }
        }
        std::fs::write(folder.join("MetaTrader5.py"), TERMINAL).expect("fake");
        // No real terminal is asked for: the copy is told one runs.
        let attach = folder.join("bridge/quantick_bridge_attach.py");
        let mut script = std::fs::read_to_string(&attach).expect("script");
        script.push_str("\nrunning_terminals = lambda: ['fake-terminal64.exe']\n");
        std::fs::write(attach, script).expect("stub");
        let built = Path::new(env!("CARGO_BIN_EXE_quantick-plugin-metatrader"));
        let program = folder.join(built.file_name().expect("a file"));
        std::fs::hard_link(built, program).expect("link the plugin");
        Self(folder)
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env("PYTHONPATH", &self.0)
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .env_remove("QUANTICK_PLUGIN_DATA_DIR")
            .env_remove("MT5_PYTHON")
            .env_remove("TRACKER")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        command
    }

    fn plugin(&self) -> Command {
        let built = Path::new(env!("CARGO_BIN_EXE_quantick-plugin-metatrader"));
        let mut command = self.command(self.0.join(built.file_name().expect("a file")));
        command.arg("replay");
        command
    }

    /// The exporter as quantick's built-in provider starts it.
    fn built_in(&self) -> Command {
        let mut command = self.command("python");
        command.arg(self.0.join("tools/export_session.py"));
        command
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether it succeeded, what it said with `out` taken out of the paths, and
/// the files it left under `out`.
async fn answer(mut command: Command, out: &Path, rest: &[&str]) -> (bool, String, Vec<String>) {
    command
        .args(["--symbol", "WINQ26", "--out"])
        .arg(out)
        .args(rest);
    let output = timeout(WAIT, command.output())
        .await
        .expect("in time")
        .expect("ran");
    // A path is escaped as JSON escapes it.
    let escaped = out.display().to_string().replace('\\', "\\\\");
    let said = String::from_utf8_lossy(&output.stderr).replace(&escaped, "<out>");
    let mut files: Vec<String> = std::fs::read_dir(out.join("WINQ26"))
        .into_iter()
        .flatten()
        .map(|entry| {
            let path = entry.expect("entry").path();
            let name = path.file_name().expect("a file").to_string_lossy();
            format!("{name}\n{}", std::fs::read_to_string(&path).expect("read"))
        })
        .collect();
    files.sort();
    (output.status.success(), said, files)
}

#[tokio::test]
async fn a_download_writes_and_says_what_the_built_in_one_does() {
    let folder = Folder::new("replay");
    let clock = ["--utc-offset-s", "-10800"];
    let day = ["--day", "2026-08-12", "--context-sessions", "2"];
    for (name, asked, files) in [("probe", &["--probe"][..], 0), ("day", &day[..], 2)] {
        let rest = [&clock[..], asked].concat();
        let built_in = answer(
            folder.built_in(),
            &folder.0.join(name).join("built-in"),
            &rest,
        )
        .await;
        let plugin = answer(folder.plugin(), &folder.0.join(name).join("plugin"), &rest).await;
        assert!(built_in.0, "{name}: {}", built_in.1);
        assert_eq!(built_in.2.len(), files, "{name}");
        assert_eq!(plugin, built_in, "{name}");
    }
}

#[tokio::test]
async fn a_cancelled_download_leaves_no_script_running() {
    let folder = Folder::new("cancel");
    let tracker = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = tracker.local_addr().expect("addr").port().to_string();
    let mut plugin = folder
        .plugin()
        .args(["--symbol", "WINQ26", "--utc-offset-s", "-10800", "--probe"])
        .arg("--out")
        .arg(folder.0.join("out"))
        .env("TRACKER", port)
        .stderr(Stdio::null())
        .spawn()
        .expect("start");
    let (mut held, _) = timeout(WAIT, tracker.accept())
        .await
        .expect("in time")
        .expect("the script attached");
    plugin.kill().await.expect("cancel");
    let mut said = Vec::new();
    // The connection ends, or is reset, when the script's process does.
    let _ = timeout(WAIT, held.read_to_end(&mut said))
        .await
        .expect("the script outlived the download");
}
