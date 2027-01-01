//! Child-process supervision, per-run secret authentication, and loopback
//! NDJSON transport for Quantick Provider Plugin Protocol v1.
//!
//! **Owner & contract:** Owns secret generation, loopback `127.0.0.1:0`
//! listening, command-line argument assembly (`--host`, `--port`,
//! `--secret-file`, optional `--config`), `hello` handshake verification, and
//! graceful child shutdown. [`connect_accepted_stream`] and [`SessionTransport`]
//! expose the socket layer directly so tests can drive the runtime over
//! loopback TCP without launching an OS subprocess.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use quantick_sources::plugin::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode,
    PluginExecution, PluginManifest, PluginToHostMsg,
};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, BufReader,
};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;
use tokio::time::timeout;
use tracing::{debug, info, warn};

use crate::PluginError;
use crate::child_settings::{self, Scrub};
use crate::process_end::{Process, remember, within};

/// Maximum accepted NDJSON line length (4 MiB) to protect against runaway
/// frames from a misbehaving plugin process.
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum time to wait for a newly launched plugin to connect and send its
/// authenticated `hello` frame.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum time to wait for a plugin process to exit after receiving
/// [`HostToPluginMsg::Shutdown`] before forcefully killing it.
pub const SHUTDOWN_GRACE_TIMEOUT: Duration = Duration::from_secs(3);

/// How long a killed process may take to be gone.
pub(crate) const KILL_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a plugin that stopped reading may hold back its `shutdown`.
pub(crate) const SHUTDOWN_WRITE_TIMEOUT: Duration = Duration::from_millis(500);

/// How much of one line a plugin writes to its stderr is logged, and how many lines a
/// second. The rest is read and dropped: a full pipe would stall the plugin.
const STDERR_LINE_BYTES: u64 = 1_024;
const STDERR_LINES_PER_SECOND: u32 = 20;

/// Log what the plugin says on its stderr until that closes, without the
/// secrets it was handed.
async fn relay_stderr(plugin_id: String, stderr: impl AsyncRead + Unpin, scrub: Scrub) {
    let mut reader = BufReader::new(stderr);
    let mut part = Vec::new();
    let mut second = tokio::time::Instant::now();
    let (mut lines, mut starts) = (0, true);
    loop {
        part.clear();
        let mut read = (&mut reader).take(STDERR_LINE_BYTES);
        if !matches!(read.read_until(b'\n', &mut part).await, Ok(1..)) {
            return;
        }
        // The rest of a line too long is a part that starts none.
        let is_start = std::mem::replace(&mut starts, part.ends_with(b"\n"));
        if second.elapsed() >= Duration::from_secs(1) {
            (second, lines) = (tokio::time::Instant::now(), 0);
        }
        if !is_start || lines >= STDERR_LINES_PER_SECOND {
            continue;
        }
        // A blank one counts too.
        lines += 1;
        let cut = !starts && part.len() as u64 == STDERR_LINE_BYTES;
        scrub.line(&mut part, cut);
        let text = String::from_utf8_lossy(&part);
        let text = text.trim();
        if !text.is_empty() {
            info!(plugin_id = %plugin_id, said = ?text, "plugin stderr");
        }
    }
}

/// The variable that names the folder a plugin keeps its own files in.
pub const DATA_DIR_ENV: &str = "QUANTICK_PLUGIN_DATA_DIR";

/// The user's data folder, set once by the launch: a plugin shipped with
/// quantick is installed outside it.
static DATA_HOME: OnceLock<PathBuf> = OnceLock::new();

/// Keep every plugin's own files under `home`.
pub fn set_data_home(home: PathBuf) {
    let _ = DATA_HOME.set(home);
}

/// `<data folder>/plugin-data/<id>` for a plugin installed under a `plugins`
/// folder: outside the plugin folder, so a new version of it loses nothing.
/// The data folder is `home`, else the one holding that `plugins` folder.
/// `None` for one run from elsewhere.
fn data_folder_path(plugin_id: &str, install_dir: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let root = install_dir.parent();
    let root = root.filter(|root| root.file_name() == Some(OsStr::new("plugins")))?;
    let home = home.or_else(|| root.parent())?;
    Some(home.join("plugin-data").join(plugin_id))
}

/// Where a start of this run is told the plugin keeps its files; not made.
#[must_use]
pub fn plugin_data_path(plugin_id: &str, install_dir: &Path) -> Option<PathBuf> {
    // The plugin runs in its own folder, where a relative path names another one.
    let home = DATA_HOME.get().map(PathBuf::as_path);
    std::path::absolute(data_folder_path(plugin_id, install_dir, home)?).ok()
}

/// [`plugin_data_path`], made; `None` too when it cannot be.
fn data_folder(plugin_id: &str, install_dir: &Path) -> Option<PathBuf> {
    let dir = plugin_data_path(plugin_id, install_dir)?;
    if let Err(error) = fs::create_dir_all(&dir) {
        warn!(plugin_id, %error, "could not make the plugin's data folder");
        return None;
    }
    Some(dir)
}

/// Monotonic counter so concurrent sessions in one process never collide on a
/// secret filename.
static SECRET_FILE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Verified metadata from a plugin's initial `hello` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginHello {
    pub plugin_id: String,
    pub version: String,
    pub data_mode: PluginDataMode,
    pub capabilities: PluginCapabilitiesWire,
    /// Present when the plugin sends orders. A market-data session ignores it.
    pub execution: Option<PluginExecution>,
}

/// What a caller may ask of a launch beyond the manifest.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// The settings file passed as `--config`. Absent, it is the `config.toml`
    /// of the plugin's folder, when there is one.
    pub config: Option<PathBuf>,
    /// The SHA-256 the executable must have, in hex digits of either case.
    ///
    /// It covers the program the manifest's command names, not the files that
    /// program loads. It is compared just before the start, so a file replaced
    /// between the check and the start is not caught.
    pub binary_sha256: Option<String>,
}

/// Generate a 32-byte cryptographically random secret encoded as 64 lowercase
/// hexadecimal characters.
///
/// # Errors
///
/// Returns an error if the OS CSPRNG fails.
pub fn generate_secret_hex() -> Result<String, PluginError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| PluginError::SecretGeneration(e.to_string()))?;
    Ok(to_hex(&bytes))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Guard that removes the per-run secret file when dropped.
#[derive(Debug)]
struct SecretFileGuard {
    path: PathBuf,
}

impl SecretFileGuard {
    fn create(dir: &Path, plugin_id: &str, secret_hex: &str) -> Result<Self, PluginError> {
        fs::create_dir_all(dir).map_err(|source| PluginError::SecretFile {
            op: "create secret directory",
            path: dir.to_path_buf(),
            source,
        })?;
        let seq = SECRET_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
        let filename = format!(".quantick-{plugin_id}-{}-{seq}.secret", std::process::id());
        let path = dir.join(filename);

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }

        let mut file = options
            .open(&path)
            .map_err(|source| PluginError::SecretFile {
                op: "create secret file",
                path: path.clone(),
                source,
            })?;
        file.write_all(secret_hex.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|source| {
                let _ = fs::remove_file(&path);
                PluginError::SecretFile {
                    op: "write secret file",
                    path: path.clone(),
                    source,
                }
            })?;

        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SecretFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Read half of an authenticated NDJSON plugin transport.
#[derive(Debug)]
pub struct SessionReader {
    reader: BufReader<OwnedReadHalf>,
    line_buf: Vec<u8>,
    /// The rest of an oversized line is still to be passed over.
    skipping: bool,
}

impl SessionReader {
    /// Read the next [`PluginToHostMsg`], ignoring blank lines. Returns
    /// `Ok(None)` on clean EOF.
    ///
    /// Cancel safe: the hub polls this inside `select!`, and a large frame
    /// arrives over many reads. Bytes read before a cancellation stay in the
    /// line buffer and the next call completes the same line.
    ///
    /// # Errors
    ///
    /// Returns an error on I/O failure, oversized line, invalid UTF-8, or
    /// invalid JSON. The call after an oversized line starts past its end.
    pub async fn recv(&mut self) -> Result<Option<PluginToHostMsg>, PluginError> {
        while self.fill_line().await? {
            let parsed = match std::str::from_utf8(&self.line_buf) {
                Ok(text) if text.trim().is_empty() => Ok(None),
                Ok(text) => crate::parse_plugin_line(text)
                    .map(Some)
                    .map_err(PluginError::InvalidMessage),
                Err(err) => Err(PluginError::FrameNotUtf8(err)),
            };
            self.line_buf.clear();
            if let Some(msg) = parsed? {
                return Ok(Some(msg));
            }
        }
        Ok(None)
    }

    /// Read the next line, blank or not, for a caller that parses it itself.
    /// Cancel safe, and `Ok(None)` on clean EOF, as [`Self::recv`].
    pub(crate) async fn recv_line(&mut self) -> Result<Option<Vec<u8>>, PluginError> {
        let read = self.fill_line().await?;
        Ok(read.then(|| std::mem::take(&mut self.line_buf)))
    }

    /// Read and drop up to the end of an oversized line, so the next call starts
    /// at a line. Cancel safe: nothing is kept but the flag.
    async fn skip_rest(&mut self) -> Result<(), PluginError> {
        while self.skipping {
            let held = (self.reader.fill_buf().await)
                .map_err(|source| PluginError::Socket { op: "read", source })?;
            let end = held.iter().position(|&byte| byte == b'\n');
            let taken = end.map_or(held.len(), |at| at + 1);
            self.skipping = end.is_none() && taken > 0;
            self.reader.consume(taken);
        }
        Ok(())
    }

    /// Complete the line in `line_buf`; `false` on clean EOF.
    async fn fill_line(&mut self) -> Result<bool, PluginError> {
        self.skip_rest().await?;
        let limit = (MAX_LINE_BYTES + 1).saturating_sub(self.line_buf.len()) as u64;
        let n = (&mut self.reader)
            .take(limit)
            .read_until(b'\n', &mut self.line_buf)
            .await
            .map_err(|source| PluginError::Socket { op: "read", source })?;
        if n == 0 && self.line_buf.is_empty() {
            return Ok(false);
        }
        if self.line_buf.len() > MAX_LINE_BYTES {
            self.skipping = !self.line_buf.ends_with(b"\n");
            self.line_buf.clear();
            return Err(PluginError::FrameTooLarge {
                limit: MAX_LINE_BYTES,
            });
        }
        Ok(true)
    }
}

/// Write half of an authenticated NDJSON plugin transport.
#[derive(Debug)]
pub struct SessionWriter {
    writer: OwnedWriteHalf,
}

impl SessionWriter {
    /// Encode and send one [`HostToPluginMsg`] terminated by `\n`.
    ///
    /// # Errors
    ///
    /// Returns an error on serialization or socket write failure.
    pub async fn send(&mut self, msg: &HostToPluginMsg) -> Result<(), PluginError> {
        let mut line = crate::encode_host_line(msg).map_err(PluginError::Encode)?;
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .await
            .map_err(|source| PluginError::Socket {
                op: "write",
                source,
            })?;
        self.writer
            .flush()
            .await
            .map_err(|source| PluginError::Socket {
                op: "flush",
                source,
            })?;
        Ok(())
    }
}

/// Bidirectional NDJSON transport over an accepted loopback TCP stream.
#[derive(Debug)]
pub struct SessionTransport {
    reader: SessionReader,
    writer: SessionWriter,
}

impl SessionTransport {
    /// Wrap a connected loopback [`TcpStream`] as an NDJSON transport.
    #[must_use]
    pub fn from_stream(stream: TcpStream) -> Self {
        let _ = stream.set_nodelay(true);
        let (read_half, write_half) = stream.into_split();
        Self {
            reader: SessionReader {
                reader: BufReader::new(read_half),
                line_buf: Vec::with_capacity(4096),
                skipping: false,
            },
            writer: SessionWriter { writer: write_half },
        }
    }

    /// Receive the next plugin frame.
    ///
    /// # Errors
    ///
    /// Propagates [`SessionReader::recv`] errors.
    pub async fn recv(&mut self) -> Result<Option<PluginToHostMsg>, PluginError> {
        self.reader.recv().await
    }

    /// Send one host frame.
    ///
    /// # Errors
    ///
    /// Propagates [`SessionWriter::send`] errors.
    pub async fn send(&mut self, msg: &HostToPluginMsg) -> Result<(), PluginError> {
        self.writer.send(msg).await
    }

    /// Split into independent reader and writer halves for concurrent hub I/O.
    #[must_use]
    pub fn into_split(self) -> (SessionReader, SessionWriter) {
        (self.reader, self.writer)
    }
}

/// Verify the `hello` handshake on an already-accepted loopback [`TcpStream`].
///
/// Checks `protocol == 1`, `plugin_id == expected_plugin_id`, and constant-time
/// secret equality. On any violation the stream is dropped immediately.
///
/// # Errors
///
/// Returns an error on timeout, premature EOF, wrong first frame, protocol
/// mismatch, plugin ID mismatch, or secret mismatch.
pub async fn connect_accepted_stream(
    stream: TcpStream,
    expected_plugin_id: &str,
    expected_secret: &str,
    handshake_timeout: Duration,
) -> Result<(PluginHello, SessionTransport), PluginError> {
    let mut transport = SessionTransport::from_stream(stream);
    let first = timeout(handshake_timeout, transport.recv())
        .await
        .map_err(|_| PluginError::HelloTimeout {
            plugin_id: expected_plugin_id.to_string(),
            secs: handshake_timeout.as_secs(),
        })??;

    let Some(msg) = first else {
        return Err(PluginError::ClosedBeforeHello {
            plugin_id: expected_plugin_id.to_string(),
        });
    };

    match msg {
        PluginToHostMsg::Hello {
            protocol,
            plugin_id,
            version,
            secret,
            data_mode,
            capabilities,
            execution,
        } => {
            if protocol != PLUGIN_PROTOCOL_VERSION_V1 {
                return Err(PluginError::UnsupportedProtocol {
                    plugin_id: expected_plugin_id.to_string(),
                    got: protocol,
                    expected: PLUGIN_PROTOCOL_VERSION_V1,
                });
            }
            if plugin_id != expected_plugin_id {
                return Err(PluginError::PluginIdMismatch {
                    expected: expected_plugin_id.to_string(),
                    got: plugin_id,
                });
            }
            let secret_ok: bool = secret.as_bytes().ct_eq(expected_secret.as_bytes()).into();
            if !secret_ok {
                return Err(PluginError::SecretMismatch {
                    plugin_id: expected_plugin_id.to_string(),
                });
            }
            Ok((
                PluginHello {
                    plugin_id,
                    version,
                    data_mode,
                    capabilities,
                    execution,
                },
                transport,
            ))
        }
        other => Err(PluginError::UnexpectedFirstFrame {
            plugin_id: expected_plugin_id.to_string(),
            frame: frame_kind(&other),
        }),
    }
}

/// The `type` of a frame, never its content, which a plugin chose.
fn frame_kind(frame: &PluginToHostMsg) -> String {
    let value = serde_json::to_value(frame).unwrap_or_default();
    value["type"].as_str().unwrap_or("unknown").to_owned()
}

/// Supervised out-of-process plugin child handle. Dropped before the process is
/// seen to be gone, it kills it and keeps it in mind (`process_end`).
#[derive(Debug)]
pub struct SupervisedProcess {
    plugin_id: String,
    process: Option<Box<dyn Process>>,
    grace: Duration,
    kill_limit: Duration,
}

impl SupervisedProcess {
    /// Supervise `process`: `grace` to end by itself, `kill_limit` once killed.
    pub(crate) fn of(
        plugin_id: &str,
        process: Box<dyn Process>,
        grace: Duration,
        kill_limit: Duration,
    ) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            process: Some(process),
            grace,
            kill_limit,
        }
    }

    /// Launch a plugin process from `manifest` in `install_dir`, listen on
    /// `127.0.0.1:0`, accept its loopback connection, and verify its `hello`.
    ///
    /// # Errors
    ///
    /// Returns an error if the manifest is invalid, the listener cannot bind,
    /// the child fails to spawn or exits before connecting, or handshake
    /// verification fails.
    pub async fn spawn_and_connect(
        manifest: &PluginManifest,
        install_dir: &Path,
    ) -> Result<(PluginHello, SessionTransport, Self), PluginError> {
        Self::spawn_with(manifest, install_dir, &LaunchOptions::default()).await
    }

    /// [`Self::spawn_and_connect`] with a settings file and a check of the
    /// executable. Nothing starts when that check fails.
    ///
    /// # Errors
    ///
    /// Returns an error as [`Self::spawn_and_connect`] does, and when the
    /// executable differs or cannot be checked.
    pub(crate) async fn spawn_with(
        manifest: &PluginManifest,
        install_dir: &Path,
        options: &LaunchOptions,
    ) -> Result<(PluginHello, SessionTransport, Self), PluginError> {
        manifest
            .validate()
            .map_err(|error| PluginError::Manifest(error.to_string()))?;
        let Program {
            command,
            path: program,
            data_dir,
        } = prepare(
            &manifest.id,
            &manifest.command[0],
            install_dir,
            options.binary_sha256.as_deref(),
        )?;
        let config_path = match &options.config {
            // The plugin runs in its own folder, where a relative path names another file.
            Some(path) => Some(std::path::absolute(path).unwrap_or_else(|_| path.clone())),
            None => Some(install_dir.join("config.toml")).filter(|path| path.is_file()),
        };
        let secret = generate_secret_hex()?;
        let settings = child_settings::for_start(manifest, data_dir.as_deref(), install_dir);
        // Only an order session checks `binary_sha256`, so a saved secret goes
        // at least to no program from outside the plugin's folder.
        if !settings.secrets.is_empty() && !is_inside(&program, install_dir) {
            return Err(PluginError::ProgramOutsideFolder {
                plugin_id: manifest.id.clone(),
            });
        }
        // Not beside the program when it can be helped: a shipped folder is
        // read only.
        let secret_dir = data_dir.as_deref().unwrap_or(install_dir);
        let secret_dir = std::path::absolute(secret_dir).unwrap_or_else(|_| secret_dir.into());
        let secret_file = SecretFileGuard::create(&secret_dir, &manifest.id, &secret)?;

        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|source| PluginError::Bind {
                plugin_id: manifest.id.clone(),
                source,
            })?;
        let port = listener
            .local_addr()
            .map_err(|source| PluginError::LocalAddr {
                plugin_id: manifest.id.clone(),
                source,
            })?
            .port();

        let mut cmd = Command::from(command);
        cmd.args(&manifest.command[1..])
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--secret-file")
            .arg(secret_file.path());

        if let Some(config_path) = &config_path {
            cmd.arg("--config").arg(config_path);
        }

        let scrub = child_settings::hand_over(settings, cmd.as_std_mut());

        cmd.kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|source| PluginError::Launch {
            plugin_id: manifest.id.clone(),
            program: program.clone(),
            source,
        })?;

        // It holds a copy of every secret.
        drop(cmd);

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(relay_stderr(manifest.id.clone(), stderr, scrub));
        }
        let child = Box::new(child);
        let mut process = Self::of(&manifest.id, child, SHUTDOWN_GRACE_TIMEOUT, KILL_TIMEOUT);

        debug!(
            plugin_id = %manifest.id,
            port,
            program = %program.display(),
            "launched plugin child process, awaiting loopback connection"
        );

        let accepted = tokio::select! {
            accepted = timeout(HANDSHAKE_TIMEOUT, listener.accept()) => match accepted {
                Ok(Ok((stream, _addr))) => Ok(stream),
                Ok(Err(source)) => Err(PluginError::Accept {
                    plugin_id: manifest.id.clone(),
                    source,
                }),
                Err(_) => Err(PluginError::ConnectTimeout {
                    plugin_id: manifest.id.clone(),
                    port,
                }),
            },
            Some(status) = within(Duration::MAX, || process.end()) => {
                Err(PluginError::ExitedBeforeConnect {
                    plugin_id: manifest.id.clone(),
                    status,
                })
            }
        };

        let connected = match accepted {
            Ok(stream) => {
                connect_accepted_stream(stream, &manifest.id, &secret, HANDSHAKE_TIMEOUT).await
            }
            Err(error) => Err(error),
        };
        // Remove the secret file immediately to minimize on-disk exposure.
        drop(secret_file);
        match connected {
            Ok((hello, transport)) => Ok((hello, transport, process)),
            Err(error) => Err(process.failed_start(error).await),
        }
    }

    /// Gracefully shut down the plugin: send [`HostToPluginMsg::Shutdown`],
    /// wait up to [`SHUTDOWN_GRACE_TIMEOUT`] for clean exit, and kill the child
    /// if still running. Every step has a limit.
    pub async fn shutdown(&mut self, writer: &mut SessionWriter) {
        let shutdown = writer.send(&HostToPluginMsg::Shutdown);
        let _ = timeout(SHUTDOWN_WRITE_TIMEOUT, shutdown).await;
        self.wait_or_kill().await;
    }

    /// Wait up to [`SHUTDOWN_GRACE_TIMEOUT`] for the exit of a plugin that was
    /// told to end, and kill it if still running.
    pub(crate) async fn wait_or_kill(&mut self) {
        if within(self.grace, || self.end()).await.is_none() {
            warn!(plugin_id = %self.plugin_id, "plugin did not exit in time; killing child");
            self.kill().await;
        }
    }

    /// Kill the process, wait at most [`KILL_TIMEOUT`] and say whether it is gone.
    async fn kill(&mut self) -> bool {
        if let Some(process) = &mut self.process {
            process.kill();
        }
        let gone = within(self.kill_limit, || self.end()).await.is_some();
        if !gone {
            warn!(plugin_id = %self.plugin_id, "a killed plugin process may still be running");
            self.let_go();
        }
        gone
    }

    /// End the process of a start that failed with `error`, which then also says
    /// when the process may still run.
    pub(crate) async fn failed_start(mut self, error: PluginError) -> PluginError {
        if self.kill().await {
            return error;
        }
        PluginError::StartOutlived(Box::new(error))
    }

    /// How the process ended, once it is gone.
    fn end(&mut self) -> Option<String> {
        let ended = || Some("ended before".to_owned());
        self.process.as_mut().map_or_else(ended, |it| it.end())
    }

    fn let_go(&mut self) {
        if let Some(mut process) = self.process.take() {
            process.kill();
            remember(&self.plugin_id, process);
        }
    }
}

impl Drop for SupervisedProcess {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// A plugin's program as every start of it finds it.
struct Program {
    command: std::process::Command,
    path: PathBuf,
    data_dir: Option<PathBuf>,
}

/// The one way a plugin's program is started: found in `install_dir`, its hash
/// checked when one is declared, run there with no console, told its own data
/// folder, its stderr piped. No argument, secret or setting is added here.
fn prepare(
    plugin_id: &str,
    command_zero: &str,
    install_dir: &Path,
    binary_sha256: Option<&str>,
) -> Result<Program, PluginError> {
    let path = resolve_executable(command_zero, install_dir);
    if let Some(expected) = binary_sha256 {
        check_program(plugin_id, &path, expected)?;
    }
    let data_dir = data_folder(plugin_id, install_dir);
    let mut command = std::process::Command::new(&path);
    match &data_dir {
        Some(dir) => command.env(DATA_DIR_ENV, dir),
        // Never one inherited from whoever started quantick.
        None => command.env_remove(DATA_DIR_ENV),
    };
    command
        .current_dir(install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    crate::hide_console(&mut command);
    Ok(Program {
        command,
        path,
        data_dir,
    })
}

/// One of a plugin's own tools, `argv` of its manifest, started as its live
/// program is and handed no secret and no setting. Only a program inside the
/// plugin's folder is one.
///
/// # Errors
///
/// [`PluginError`] when the program is outside the folder or differs from
/// `binary_sha256`.
pub fn tool_command(
    plugin_id: &str,
    argv: &[String],
    install_dir: &Path,
    binary_sha256: Option<&str>,
) -> Result<std::process::Command, PluginError> {
    let outside = || PluginError::ProgramOutsideFolder {
        plugin_id: plugin_id.to_owned(),
    };
    let (first, rest) = argv.split_first().ok_or_else(outside)?;
    let mut program = prepare(plugin_id, first, install_dir, binary_sha256)?;
    if !is_inside(&program.path, install_dir) {
        return Err(outside());
    }
    program.command.args(rest);
    Ok(program.command)
}

/// Resolve `command[0]` against `install_dir` when a matching file exists
/// inside `install_dir`; otherwise leave it for `PATH` resolution.
pub(crate) fn resolve_executable(command_zero: &str, install_dir: &Path) -> PathBuf {
    let candidate = Path::new(command_zero);
    if candidate.is_absolute() {
        return candidate.to_path_buf();
    }
    let in_install = install_dir.join(candidate);
    if in_install.is_file() {
        return in_install;
    }
    #[cfg(windows)]
    {
        if candidate.extension().is_none() {
            let with_exe = install_dir.join(format!("{command_zero}.exe"));
            if with_exe.is_file() {
                return with_exe;
            }
        }
    }
    candidate.to_path_buf()
}

/// Whether `program` is a file of `folder`, links followed. A name left to
/// `PATH` is not one.
fn is_inside(program: &Path, folder: &Path) -> bool {
    let real = |path: &Path| fs::canonicalize(path).ok();
    program.starts_with(folder)
        && real(program)
            .zip(real(folder))
            .is_some_and(|(program, folder)| program.starts_with(folder))
}

/// Compare the SHA-256 of the file that `program` starts with `expected`.
fn check_program(plugin_id: &str, program: &Path, expected: &str) -> Result<(), PluginError> {
    let plugin_id = plugin_id.to_string();
    // A name left to `PATH` or to a relative folder may start another file than
    // the one read here, and Windows prefers `x.exe` when asked for `x`.
    let is_exe = |extension: &OsStr| extension.eq_ignore_ascii_case("exe");
    if !program.is_absolute() || (cfg!(windows) && !program.extension().is_some_and(is_exe)) {
        return Err(PluginError::ProgramUncheckable { plugin_id });
    }
    match fs::read(program) {
        Ok(bytes) if to_hex(&Sha256::digest(&bytes)).eq_ignore_ascii_case(expected) => Ok(()),
        Ok(_) => Err(PluginError::ProgramHash { plugin_id }),
        Err(source) => Err(PluginError::ProgramUnreadable { plugin_id, source }),
    }
}

#[cfg(test)]
#[path = "supervisor_tests.rs"]
mod supervisor_tests;
