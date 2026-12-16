//! Single-connection Cedro Socket Crystal PRO TCP client with handshake, host failover,
//! `E:12` redirect, `E:6`/`E:7`/`E:8`/`E:9` anti-lockout stop, dedicated reader task, and `QUIT`.

use std::fmt;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{debug, info, warn};

use crate::protocol::{
    CedroMessage, cmd_get_permissions, cmd_get_time, cmd_quit, cmd_subscribe_warnings, parse_line,
};

/// Default bounded channel capacity for the dedicated TCP reader task.
pub const DEFAULT_READER_CHANNEL_CAPACITY: usize = 8_192;

/// Defensive upper bound on a single TCP line from Cedro (1 MiB).
pub const MAX_LINE_BYTES: usize = 1_048_576;

/// Connection and credential configuration for Cedro Socket Crystal PRO.
#[derive(Clone)]
pub struct CedroConfig {
    pub hosts: Vec<String>,
    pub user: String,
    pub password: String,
    pub software_key: String,
    pub connect_timeout: Duration,
    pub handshake_timeout: Duration,
    pub reader_channel_capacity: usize,
}

impl fmt::Debug for CedroConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CedroConfig")
            .field("hosts", &self.hosts)
            .field("user", &self.user)
            .field("password", &"[REDACTED]")
            .field("software_key", &"[REDACTED]")
            .field("connect_timeout", &self.connect_timeout)
            .field("handshake_timeout", &self.handshake_timeout)
            .field("reader_channel_capacity", &self.reader_channel_capacity)
            .finish()
    }
}

impl CedroConfig {
    pub fn default_hosts() -> Vec<String> {
        vec![
            "datafeed1.cedrotech.com:81".to_string(),
            "datafeed2.cedrotech.com:81".to_string(),
        ]
    }
}

/// Outcome of attempting to connect and authenticate against a Cedro server.
#[derive(Debug)]
pub enum ConnectError {
    /// Server rejected login with `E:6`, `E:7`, `E:8`, or `E:9` — MUST NOT auto-reconnect.
    AuthLockout { code: u32, detail: String },
    /// Server requested redirect via `E:12:<host>`.
    Redirect { host: String },
    /// Transient I/O or timeout failure; caller may fail over to the next host.
    Transient(String),
}

/// Active single TCP connection to Cedro Crystal PRO.
pub struct CedroConnection {
    host: String,
    writer: OwnedWriteHalf,
    pub rx: mpsc::Receiver<CedroMessage>,
    reader_task: JoinHandle<()>,
}

impl CedroConnection {
    /// Connect to the first working host in `config.hosts`, following `E:12` redirects if issued
    /// during the handshake. Never retries on `E:6`/`E:7`/`E:8`/`E:9`.
    pub async fn connect_with_failover(config: &CedroConfig) -> Result<Self, ConnectError> {
        if config.hosts.is_empty() {
            return Err(ConnectError::Transient(
                "No Cedro hosts configured".to_string(),
            ));
        }

        let mut last_err = ConnectError::Transient("No Cedro host reachable".to_string());

        for host in &config.hosts {
            match Self::connect_following_redirects(host, config, 3).await {
                Ok(conn) => return Ok(conn),
                Err(err @ ConnectError::AuthLockout { .. }) => return Err(err),
                Err(err) => {
                    warn!(host = %host, "Cedro host connection failed; trying next host");
                    last_err = err;
                }
            }
        }

        Err(last_err)
    }

    /// Connect directly to a specific host (e.g. from `E:12:<host>`), following up to `max_hops`
    /// additional redirects.
    pub async fn connect_following_redirects(
        initial_host: &str,
        config: &CedroConfig,
        max_hops: usize,
    ) -> Result<Self, ConnectError> {
        let mut current = normalize_host(initial_host);
        for _ in 0..=max_hops {
            match connect_single_host(&current, config).await {
                Ok(conn) => return Ok(conn),
                Err(ConnectError::Redirect { host }) => {
                    let next = normalize_host(&host);
                    info!(from = %current, to = %next, "Cedro E:12 redirect during handshake");
                    current = next;
                }
                Err(err) => return Err(err),
            }
        }
        Err(ConnectError::Transient(format!(
            "Too many Cedro E:12 redirects starting from {initial_host}"
        )))
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// Send a raw protocol command line (must include trailing `\r\n`).
    pub async fn send_raw(&mut self, command: &str) -> std::io::Result<()> {
        self.writer.write_all(command.as_bytes()).await?;
        self.writer.flush().await
    }

    /// Send the standard post-login initialization commands (`SWM`, `GTC`, `GUP PM`).
    pub async fn send_init_commands(&mut self) -> std::io::Result<()> {
        self.send_raw(cmd_subscribe_warnings()).await?;
        self.send_raw(cmd_get_time()).await?;
        self.send_raw(cmd_get_permissions()).await?;
        Ok(())
    }

    /// Send `QUIT\r\n`, flush, shut down TCP write half, and abort the reader task cleanly.
    pub async fn quit_and_close(mut self) {
        let _ = timeout(Duration::from_secs(2), async {
            let _ = self.writer.write_all(cmd_quit().as_bytes()).await;
            let _ = self.writer.flush().await;
            let _ = self.writer.shutdown().await;
        })
        .await;
        self.reader_task.abort();
    }

    /// Drop the connection without sending `QUIT` (used when the server already kicked us).
    pub fn close_immediately(self) {
        self.reader_task.abort();
    }
}

/// Ensure a Cedro host string includes a port (defaults to `:81`).
pub fn normalize_host(host: &str) -> String {
    let trimmed = host.trim();
    if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:81")
    }
}

async fn connect_single_host(
    host: &str,
    config: &CedroConfig,
) -> Result<CedroConnection, ConnectError> {
    info!(host = %host, "Connecting to Cedro Socket Crystal PRO");
    let stream = timeout(config.connect_timeout, TcpStream::connect(host))
        .await
        .map_err(|_| ConnectError::Transient(format!("TCP connect timeout to {host}")))?
        .map_err(|e| ConnectError::Transient(format!("TCP connect error to {host}: {e}")))?;

    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();

    let leftover = timeout(
        config.handshake_timeout,
        perform_handshake(&mut reader, &mut writer, config),
    )
    .await
    .map_err(|_| ConnectError::Transient(format!("Cedro handshake timeout on {host}")))??;

    let capacity = config.reader_channel_capacity.max(64);
    let (tx, rx) = mpsc::channel(capacity);
    let reader_task = tokio::spawn(run_reader_loop(reader, leftover, tx));

    info!(host = %host, "Connected and authenticated to Cedro Socket Crystal PRO");
    Ok(CedroConnection {
        host: host.to_string(),
        writer,
        rx,
        reader_task,
    })
}

async fn perform_handshake(
    reader: &mut OwnedReadHalf,
    writer: &mut OwnedWriteHalf,
    config: &CedroConfig,
) -> Result<Vec<u8>, ConnectError> {
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let mut sent_software_key = false;
    let mut sent_user = false;
    let mut sent_password = false;

    loop {
        // First inspect any complete lines already buffered.
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            debug!(handshake_line = %trimmed, "Cedro handshake line");

            match parse_line(trimmed) {
                CedroMessage::Connected => return Ok(buf),
                CedroMessage::Redirect { host } => return Err(ConnectError::Redirect { host }),
                CedroMessage::AuthLockoutError { code, detail } => {
                    return Err(ConnectError::AuthLockout { code, detail });
                }
                _ => {}
            }

            if respond_to_prompt(
                trimmed,
                writer,
                config,
                &mut sent_software_key,
                &mut sent_user,
                &mut sent_password,
            )
            .await?
            {
                continue;
            }
        }

        // Also check partial prompt without trailing newline (e.g. `Username:` or `Password:`).
        if !buf.is_empty() {
            let partial = String::from_utf8_lossy(&buf).into_owned();
            let trimmed = partial.trim();
            if trimmed.to_ascii_lowercase().contains("you are connected") {
                buf.clear();
                return Ok(buf);
            }
            if respond_to_prompt(
                trimmed,
                writer,
                config,
                &mut sent_software_key,
                &mut sent_user,
                &mut sent_password,
            )
            .await?
            {
                buf.clear();
            }
        }

        let n = reader.read(&mut tmp).await.map_err(|e| {
            ConnectError::Transient(format!("I/O error during Cedro handshake: {e}"))
        })?;
        if n == 0 {
            return Err(ConnectError::Transient(
                "Cedro closed TCP connection during handshake".to_string(),
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
    }
}

async fn respond_to_prompt(
    text: &str,
    writer: &mut OwnedWriteHalf,
    config: &CedroConfig,
    sent_software_key: &mut bool,
    sent_user: &mut bool,
    sent_password: &mut bool,
) -> Result<bool, ConnectError> {
    let lower = text.to_ascii_lowercase();

    if !*sent_software_key
        && (lower.contains("software key")
            || lower.contains("softwarekey")
            || lower.contains("enter key")
            || lower == "key:"
            // Live servers print only this line and wait for the key, even an empty one.
            || lower.trim() == "connecting...")
    {
        let payload = format!("{}\r\n", config.software_key);
        writer
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed sending software key: {e}")))?;
        writer
            .flush()
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed flushing software key: {e}")))?;
        *sent_software_key = true;
        return Ok(true);
    }

    if !*sent_user && (lower.contains("username:") || lower.contains("login:")) {
        let payload = format!("{}\r\n", config.user);
        writer
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed sending username: {e}")))?;
        writer
            .flush()
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed flushing username: {e}")))?;
        *sent_user = true;
        return Ok(true);
    }

    if !*sent_password && lower.contains("password:") {
        let payload = format!("{}\r\n", config.password);
        writer
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed sending password: {e}")))?;
        writer
            .flush()
            .await
            .map_err(|e| ConnectError::Transient(format!("Failed flushing password: {e}")))?;
        *sent_password = true;
        return Ok(true);
    }

    Ok(false)
}

/// The venue's lines exactly as they arrived after the login, each behind
/// its arrival time in Unix milliseconds and a tab, appended to the file
/// `CEDRO_PLUGIN_CAPTURE` names: a session to replay against. The login
/// exchange happens before the reader starts, so no credential is written.
struct RawCapture {
    file: Option<std::io::BufWriter<std::fs::File>>,
}

impl RawCapture {
    fn from_env() -> Self {
        let file = std::env::var_os("CEDRO_PLUGIN_CAPTURE").and_then(|path| {
            match std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                Ok(file) => Some(std::io::BufWriter::with_capacity(1 << 16, file)),
                Err(err) => {
                    warn!(error = %err, "Cedro raw capture file could not be opened");
                    None
                }
            }
        });
        Self { file }
    }

    fn line(&mut self, line: &[u8]) {
        use std::io::Write;
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_millis());
        let written = write!(file, "{now_ms}\t").and_then(|()| file.write_all(line));
        if let Err(err) = written {
            warn!(error = %err, "Cedro raw capture stopped: write failed");
            self.file = None;
        }
    }

    fn flush(&mut self) {
        use std::io::Write;
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
    }
}

async fn run_reader_loop(
    mut reader: OwnedReadHalf,
    mut buf: Vec<u8>,
    tx: mpsc::Sender<CedroMessage>,
) {
    let mut tmp = [0u8; 8192];
    let mut capture = RawCapture::from_env();

    loop {
        while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
            capture.line(&line_bytes);
            let line = String::from_utf8_lossy(&line_bytes);
            let msg = parse_line(&line);
            if matches!(msg, CedroMessage::Empty) {
                continue;
            }
            if tx.send(msg).await.is_err() {
                return;
            }
        }

        capture.flush();
        match reader.read(&mut tmp).await {
            Ok(0) => {
                if !buf.is_empty() {
                    let tail = String::from_utf8_lossy(&buf);
                    let msg = parse_line(&tail);
                    if !matches!(msg, CedroMessage::Empty) {
                        let _ = tx.send(msg).await;
                    }
                }
                debug!("Cedro TCP reader reached EOF");
                return;
            }
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.len() > MAX_LINE_BYTES {
                    warn!(
                        bytes = buf.len(),
                        limit = MAX_LINE_BYTES,
                        "Cedro line exceeded maximum length guard; dropping oversized buffer"
                    );
                    buf.clear();
                }
            }
            Err(err) => {
                warn!(error = %err, "Cedro TCP reader I/O error");
                return;
            }
        }
    }
}
