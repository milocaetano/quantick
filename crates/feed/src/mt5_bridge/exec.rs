//! Starting the MetaTrader *execution* bridge: the second process beside the
//! tick bridge, which carries orders to the logged-in terminal.
//!
//! It is found and launched exactly as the tick bridge is — the same script
//! search ([`resolve_script`]), the same interpreter fallbacks
//! ([`interpreter_candidates`]) — but supervised by nobody: the broker venue
//! sees the link drop and disarms, and the next time a broker route is asked
//! for ([`BrokerConnector::revive`]), a fresh process is launched if the old
//! one has exited; it dials the same listener and the same venue. The process
//! ends with its owner, but for one whose kill switch is latched when the
//! app dies (`PROTOCOL.md`, "When quantick dies").
//!
//! [`Mt5Connector`] is that owner: the route's [`BrokerConnector`], which
//! listens on the configured loopback port, launches the bridge and builds
//! the MetaTrader venue over the socket.
//!
//! The bridge is handed the path of this run's secret file (`--secret-file`),
//! never the secret, which a process list would show. With no secret there
//! is no listener (`PROTOCOL.md`, "Execution channel").

use std::io::{BufRead as _, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use quantick_broker_mt5::{BridgeSecret, BrokerConfig, Mt5Venue, TcpBridgeLink};
use quantick_control_local::secret_file::{PublishedSecret, publish_secret};
use quantick_feed_mt5::MAX_LINE_BYTES;
use quantick_sources::config::MetaTraderBrokerSettings;
use quantick_trading::{BrokerConnector, BrokerVenue};
use tracing::{info, warn};

use super::{default_search_roots, interpreter_candidates, log_bridge_line, resolve_script};

/// The MetaTrader route's connector: `[broker.metatrader]`, and the bridge
/// it launched, ended with it.
#[derive(Debug)]
pub struct Mt5Connector {
    settings: MetaTraderBrokerSettings,
    bridge: Option<ExecBridge>,
    /// A venue was built and its listener waits for a bridge to dial.
    listening: bool,
    /// This run's secret and the file it is published in, drawn at the
    /// first connect and kept for every later listener and relaunch.
    auth: Option<ExecAuth>,
}

/// The secret a bridge must send first, and its private file, removed with
/// the connector.
#[derive(Debug)]
struct ExecAuth {
    secret: BridgeSecret,
    file: PublishedSecret,
}

/// Connectors this process has published a secret for: the file stem's
/// second number, so two connectors in one process never share a file that
/// each would remove as its own.
static PUBLISHED: AtomicU64 = AtomicU64::new(0);

impl ExecAuth {
    fn publish() -> Option<Self> {
        let drawn = BridgeSecret::generate().map_err(|error| error.to_string());
        let published = drawn.and_then(|secret| {
            let n = PUBLISHED.fetch_add(1, Ordering::Relaxed);
            let stem = format!("mt5-exec-{}-{n}", std::process::id());
            publish_secret(&stem, secret.to_hex().as_bytes())
                .map(|file| Self { secret, file })
                .map_err(|error| error.to_string())
        });
        match published {
            Ok(auth) => {
                info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_EXEC_SECRET_PUBLISHED",
                    path = %auth.file.path().display(),
                    "published the execution bridge's secret; a bridge started by hand takes --secret-file with this path"
                );
                Some(auth)
            }
            Err(error) => {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_EXEC_SECRET_UNPUBLISHED",
                    %error,
                    action = "execution_stays_off",
                    "could not publish the execution bridge's secret; not listening for a bridge"
                );
                None
            }
        }
    }
}

impl Mt5Connector {
    #[must_use]
    pub fn new(settings: MetaTraderBrokerSettings) -> Self {
        Self {
            settings,
            bridge: None,
            listening: false,
            auth: None,
        }
    }
}

impl BrokerConnector for Mt5Connector {
    fn label(&self) -> &'static str {
        "MetaTrader 5"
    }

    fn connect(&mut self, symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        if self.auth.is_none() {
            self.auth = ExecAuth::publish();
        }
        let auth = self.auth.as_ref()?;
        let settings = &self.settings;
        let link = match TcpBridgeLink::listen(settings.exec_port, auth.secret.clone()) {
            Ok(link) => link,
            Err(error) => {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "BROKER_EXEC_LISTEN_FAILED",
                    port = settings.exec_port,
                    %error,
                    action = "retry_when_the_list_opens",
                    "could not listen for the execution bridge"
                );
                return None;
            }
        };
        self.listening = true;
        self.bridge = ExecBridge::launch(settings, symbol, auth.file.path());
        // Unique per run: the process and the moment it built the venue.
        let started_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let config = BrokerConfig {
            symbol: symbol.to_owned(),
            magic: settings.magic,
            deviation_points: settings.deviation_points,
            session_tag: format!("q{}-{started_ms}", std::process::id()),
        };
        Some(Box::new(Mt5Venue::new(config, Box::new(link))))
    }

    fn revive(&mut self, symbol: &str) {
        if !self.listening || self.bridge.as_mut().is_some_and(ExecBridge::running) {
            return;
        }
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_EXEC_BRIDGE_RELAUNCH",
            port = self.settings.exec_port,
            "the execution bridge is not running; starting it again"
        );
        // The listener is still the venue's: the new process dials it, and
        // its new instance tells the venue nothing it sent is remembered.
        self.bridge = None;
        let Some(auth) = &self.auth else {
            return;
        };
        self.bridge = ExecBridge::launch(&self.settings, symbol, auth.file.path());
    }
}

/// A running execution bridge, ended when dropped.
#[derive(Debug)]
pub struct ExecBridge {
    child: Child,
}

impl ExecBridge {
    /// Launch the configured `exec_bridge_command` (program plus arguments)
    /// dialing `127.0.0.1:exec_port`, watching `symbol`, proving itself with
    /// the secret in `secret_file`, told the magic, the slippage and the
    /// kill-switch file its own latch acts on.
    /// `None` when the command is empty, the script cannot be found or no
    /// interpreter starts — each logged with its reason.
    #[must_use]
    pub fn launch(
        settings: &MetaTraderBrokerSettings,
        symbol: &str,
        secret_file: &Path,
    ) -> Option<Self> {
        let port = settings.exec_port;
        let Some((program, extra)) = settings.exec_bridge_command.split_first() else {
            info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_EXEC_BRIDGE_NOT_CONFIGURED",
                action = "wait_for_manual_bridge",
                "exec_bridge_command is empty; not starting an execution bridge"
            );
            return None;
        };
        let mut args = extra.to_vec();
        if let Some(first) = args.first_mut() {
            let roots = default_search_roots();
            let Some(found) = resolve_script(first, &roots) else {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_EXEC_BRIDGE_SCRIPT_MISSING",
                    script = %first,
                    action = "wait_for_manual_bridge",
                    "the execution bridge script was not found"
                );
                return None;
            };
            *first = found.to_string_lossy().into_owned();
        }
        args.extend([
            "--magic".to_owned(),
            settings.magic.to_string(),
            "--deviation".to_owned(),
            settings.deviation_points.to_string(),
        ]);
        let halt_file = (settings.halt_file.iter())
            .flat_map(|path| [std::ffi::OsStr::new("--halt-file"), path.as_os_str()]);
        for candidate in interpreter_candidates(program) {
            let mut command = Command::new(&candidate);
            command
                .args(&args)
                .arg("--host")
                .arg("127.0.0.1")
                .arg("--port")
                .arg(port.to_string())
                .arg("--symbol")
                .arg(symbol)
                .arg("--secret-file")
                .arg(secret_file)
                .args(halt_file.clone())
                .stdin(Stdio::null())
                // Read rather than discarded: the bridge logs every answer
                // the terminal gave (a refusal's retcode, its comment, the
                // request it answered), and a traceback says why it died.
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            quantick_plugin_host::hide_console(&mut command);
            let spawned = command.spawn();
            match spawned {
                Ok(mut child) => {
                    relay_output(child.stdout.take(), symbol);
                    relay_output(child.stderr.take(), symbol);
                    info!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "MT5_EXEC_BRIDGE_SPAWNED",
                        program = %candidate,
                        pid = child.id(),
                        port,
                        "started the execution bridge"
                    );
                    return Some(Self { child });
                }
                Err(error) => warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_EXEC_BRIDGE_SPAWN_FAILED",
                    program = %candidate,
                    %error,
                    action = "try_next_candidate",
                    "could not start the execution bridge"
                ),
            }
        }
        None
    }

    /// Whether the process is still running.
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The process id, for a log line or a test that ends it.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.child.id()
    }
}

/// Read `source`, one of the bridge's output pipes, on a thread of its own
/// until it closes, logging every line. A pipe nobody reads fills and stalls
/// the bridge; one that cannot be read is dropped, and the bridge's next
/// write fails it - a stopped bridge the venue reads as a lost link.
fn relay_output(source: Option<impl Read + Send + 'static>, symbol: &str) {
    let Some(source) = source else {
        return;
    };
    let symbol = symbol.to_owned();
    let spawned = std::thread::Builder::new()
        .name("mt5-exec-bridge-output".to_owned())
        .spawn(move || {
            relay_lines(source, |line| {
                log_bridge_line("MT5_EXEC_BRIDGE_SAID", &symbol, line);
            });
        });
    if let Err(error) = spawned {
        warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_EXEC_BRIDGE_OUTPUT_UNREAD",
            %error,
            action = "bridge_output_dropped",
            "could not start reading the execution bridge's output"
        );
    }
}

/// Hand `said` every non-blank line `source` prints until it closes, trimmed.
/// A line over [`MAX_LINE_BYTES`] is named rather than held, so a runaway
/// bridge cannot grow memory without limit.
pub(super) fn relay_lines(source: impl Read, mut said: impl FnMut(&str)) {
    let mut reader = BufReader::new(source);
    let limit = MAX_LINE_BYTES as u64 + 1;
    let mut buffer = Vec::new();
    // Inside a line already reported as too long, until its newline.
    let mut skipping = false;
    loop {
        buffer.clear();
        match (&mut reader).take(limit).read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let ended = buffer.last() == Some(&b'\n');
        if skipping {
            skipping = !ended;
            continue;
        }
        if !ended && buffer.len() as u64 >= limit {
            skipping = true;
            said(&format!("a line over {MAX_LINE_BYTES} bytes was skipped"));
            continue;
        }
        let text = String::from_utf8_lossy(&buffer);
        let line = text.trim();
        if !line.is_empty() {
            said(line);
        }
    }
}

impl Drop for ExecBridge {
    fn drop(&mut self) {
        // A crash: the bridge sees it, and ends unless its kill switch is
        // latched, which must go on closing.
        if std::thread::panicking() {
            return;
        }
        // The bridge only relays; ending it closes the link, which the venue
        // reads as lost and disarms on. Orders already at the broker stay.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
