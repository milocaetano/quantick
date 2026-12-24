//! The core's side of one execution session: launch, handshake, typed messages.
//!
//! Every wait has a deadline and ends in a [`Failure`], never in a pass. The
//! child process is killed and reaped when its [`FakeCore`] is dropped, on a
//! panic too.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use quantick_plugin_protocol::{
    Decimal, ExecutionQuote, HostToPluginMsg, OrderReport, OrderStatus, PLUGIN_PROTOCOL_VERSION_V1,
    PluginExecution, PluginToHostMsg,
};

/// How long a launched plugin has to connect, and then to say `hello`.
const HANDSHAKE: Duration = Duration::from_secs(30);
/// How often a condition outside the socket is looked at again.
const TICK: Duration = Duration::from_millis(5);

/// Why a session or a scenario failed.
#[derive(Debug)]
pub enum Failure {
    /// The session never started: the launch or the `hello` was refused.
    Refused(String),
    /// The plugin broke a rule.
    Broken(String),
    /// The deadline passed while waiting for this.
    Timeout(String),
    /// The plugin closed the connection in the middle of a scenario.
    Closed,
    Io(io::Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) => write!(f, "session refused: {why}"),
            Self::Broken(why) => write!(f, "rule broken: {why}"),
            Self::Timeout(what) => write!(f, "timed out waiting for {what}"),
            Self::Closed => f.write_str("the plugin closed the connection"),
            Self::Io(error) => write!(f, "i/o: {error}"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// The plugin to launch, and how patient the core is with it.
#[derive(Debug, Clone)]
pub struct PluginCommand {
    pub program: PathBuf,
    /// Arguments before the ones the core appends.
    pub args: Vec<String>,
    /// The id its `hello` must carry.
    pub plugin_id: String,
    pub config: Option<PathBuf>,
    /// An existing directory for the secret file, removed again after the `hello`.
    pub dir: PathBuf,
    /// The longest any single wait may take.
    pub deadline: Duration,
    /// How long the core listens before it says that nothing more happened. A
    /// plugin that breaks a rule later than this is not caught.
    pub quiet: Duration,
}

/// How the core ends a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goodbye {
    EndOfFile,
    Shutdown,
}

/// A running plugin with an accepted execution session.
#[derive(Debug)]
pub struct FakeCore {
    plugin: PluginCommand,
    child: OwnedChild,
    stream: TcpStream,
    inbox: Receiver<serde_json::Result<PluginToHostMsg>>,
    log: Vec<PluginToHostMsg>,
    /// The first message in `log` that arrived after the last send.
    mark: usize,
    execution: PluginExecution,
    last_request: u64,
}

impl FakeCore {
    /// Launch the plugin and accept its execution session.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Refused`] for a plugin that exits, never connects, or
    /// whose `hello` the core does not accept.
    pub fn launch(plugin: &PluginCommand) -> Result<Self, Failure> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let secret = secret();
        let secret_file = SecretFile::create(&plugin.dir, &secret)?;
        let mut command = Command::new(&plugin.program);
        command
            .args(&plugin.args)
            .args(["--host", "127.0.0.1", "--port"])
            .arg(listener.local_addr()?.port().to_string())
            .arg("--secret-file")
            .arg(&secret_file.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        if let Some(config) = &plugin.config {
            command.arg("--config").arg(config);
        }
        let mut child = OwnedChild(command.spawn()?);
        let stream = accept(&listener, &mut child)?;
        let inbox = read_lines(stream.try_clone()?);
        let hello = match inbox.recv_timeout(HANDSHAKE) {
            Ok(Ok(message)) => message,
            Ok(Err(error)) => return refused(format!("unreadable hello: {error}")),
            Err(_) => return refused("no hello"),
        };
        let execution = accept_hello(hello, &plugin.plugin_id, &secret)?;
        Ok(Self {
            plugin: plugin.clone(),
            child,
            stream,
            inbox,
            log: Vec::new(),
            mark: 0,
            execution,
            last_request: 0,
        })
    }

    /// What the plugin declared in its `hello`.
    #[must_use]
    pub fn execution(&self) -> &PluginExecution {
        &self.execution
    }

    /// The next `request` number of this session.
    pub fn request(&mut self) -> u64 {
        self.last_request += 1;
        self.last_request
    }

    /// Send one message. Later waits look at what arrives from here on.
    ///
    /// # Errors
    ///
    /// Returns an error when the plugin is gone or sent something unreadable.
    pub fn send(&mut self, message: &HostToPluginMsg) -> Result<(), Failure> {
        while self.pump(Duration::ZERO)? {}
        self.mark = self.log.len();
        let mut line = serde_json::to_string(message).map_err(io::Error::from)?;
        line.push('\n');
        self.stream.write_all(line.as_bytes())?;
        Ok(())
    }

    /// Wait for a message since the last send that `pick` accepts.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] naming `what` when the deadline passes.
    pub fn wait_for<T>(
        &mut self,
        what: &str,
        mut pick: impl FnMut(&PluginToHostMsg) -> Option<T>,
    ) -> Result<T, Failure> {
        let deadline = self.deadline();
        let mut next = self.mark;
        loop {
            while let Some(message) = self.log.get(next) {
                next += 1;
                if let Some(found) = pick(message) {
                    return Ok(found);
                }
            }
            self.tick(deadline, what)?;
        }
    }

    /// Wait until `ready`, a condition outside the socket, holds.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] naming `what` when the deadline passes.
    pub fn wait_until(
        &mut self,
        what: &str,
        mut ready: impl FnMut() -> bool,
    ) -> Result<(), Failure> {
        let deadline = self.deadline();
        while !ready() {
            self.tick(deadline, what)?;
        }
        Ok(())
    }

    /// Wait until the newest report on `id` has this status, and return it.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] when the deadline passes.
    pub fn order(&mut self, id: &str, status: OrderStatus) -> Result<OrderReport, Failure> {
        let deadline = self.deadline();
        let what = format!("order '{id}' to be reported {status:?}");
        loop {
            let newest = self.log.iter().rev().find_map(|message| match message {
                PluginToHostMsg::OrderReport(report) if report.id.as_deref() == Some(id) => {
                    Some(report)
                }
                _ => None,
            });
            if let Some(report) = newest
                && report.status == status
            {
                return Ok(report.clone());
            }
            self.tick(deadline, &what)?;
        }
    }

    /// Wait until the plugin has handled everything sent so far, by a `ping` and
    /// its `pong`.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] when the deadline passes.
    pub fn barrier(&mut self) -> Result<(), Failure> {
        let seq = self.log.len() as u64;
        self.send(&HostToPluginMsg::Ping { seq })?;
        self.wait_for("a pong", |message| {
            (*message == PluginToHostMsg::Pong { seq }).then_some(())
        })
    }

    /// Wait until the newest position reported on `symbol` is `net`.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] when the deadline passes.
    pub fn position(&mut self, symbol: &str, net: Decimal) -> Result<(), Failure> {
        let deadline = self.deadline();
        let what = format!("a position of {net}");
        loop {
            let newest = self.log.iter().rev().find_map(|message| match message {
                PluginToHostMsg::PositionReport(position) if position.symbol == symbol => {
                    Some(position.net)
                }
                _ => None,
            });
            if newest == Some(net) {
                return Ok(());
            }
            self.tick(deadline, &what)?;
        }
    }

    /// Listen for this long. Only a check that nothing more happened, or the pause
    /// before a question is asked again, may wait a fixed time.
    ///
    /// # Errors
    ///
    /// Returns an error when the plugin is gone or sent something unreadable.
    pub fn listen(&mut self, time: Duration) -> Result<(), Failure> {
        let until = Instant::now() + time;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            self.pump(left)?;
        }
    }

    /// End the session and wait for the process to exit by itself.
    ///
    /// # Errors
    ///
    /// Returns [`Failure::Timeout`] when it is still running at the deadline.
    pub fn leave(&mut self, goodbye: Goodbye) -> Result<(), Failure> {
        match goodbye {
            Goodbye::EndOfFile => self.stream.shutdown(Shutdown::Write)?,
            Goodbye::Shutdown => self.send(&HostToPluginMsg::Shutdown)?,
        }
        let deadline = self.deadline();
        while self.child.0.try_wait()?.is_none() {
            if Instant::now() >= deadline {
                return Err(Failure::Timeout(format!(
                    "the plugin to exit after {goodbye:?}"
                )));
            }
            thread::sleep(TICK);
        }
        Ok(())
    }

    /// End the session by end of file and start a new process and session.
    ///
    /// # Errors
    ///
    /// Returns what [`FakeCore::leave`] or [`FakeCore::launch`] returns.
    pub fn restart(&mut self) -> Result<(), Failure> {
        self.leave(Goodbye::EndOfFile)?;
        *self = Self::launch(&self.plugin)?;
        Ok(())
    }

    /// The plugin's `quiet` time.
    #[must_use]
    pub fn quiet(&self) -> Duration {
        self.plugin.quiet
    }

    /// The moment a wait that starts now gives up.
    #[must_use]
    pub fn deadline(&self) -> Instant {
        Instant::now() + self.plugin.deadline
    }

    fn tick(&mut self, deadline: Instant, what: &str) -> Result<(), Failure> {
        if Instant::now() >= deadline {
            return Err(Failure::Timeout(what.to_string()));
        }
        self.pump(TICK).map(drop)
    }

    /// Read at most one message, checked by type; `false` when none came.
    fn pump(&mut self, wait: Duration) -> Result<bool, Failure> {
        let message = match self.inbox.recv_timeout(wait) {
            Ok(Ok(message)) => message,
            Ok(Err(error)) => return Err(Failure::Broken(format!("unreadable message: {error}"))),
            Err(RecvTimeoutError::Timeout) => return Ok(false),
            Err(RecvTimeoutError::Disconnected) => return Err(Failure::Closed),
        };
        let reports: &[OrderReport] = match &message {
            PluginToHostMsg::OrderReport(report) => std::slice::from_ref(report),
            PluginToHostMsg::ExecSnapshot { orders, .. } => orders,
            _ => &[],
        };
        for report in reports {
            report
                .validate()
                .map_err(|error| Failure::Broken(error.to_string()))?;
        }
        self.log.push(message);
        Ok(true)
    }
}

fn refused<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Refused(why.into()))
}

fn accept(listener: &TcpListener, child: &mut OwnedChild) -> Result<TcpStream, Failure> {
    let deadline = Instant::now() + HANDSHAKE;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Windows hands the listener's mode down to the stream.
                stream.set_nonblocking(false)?;
                stream.set_nodelay(true)?;
                stream.set_write_timeout(Some(HANDSHAKE))?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        if let Some(status) = child.0.try_wait()? {
            return refused(format!("the plugin exited before connecting ({status})"));
        }
        if Instant::now() >= deadline {
            return refused("the plugin never connected");
        }
        thread::sleep(TICK);
    }
}

/// The reader thread ends with the connection, which ends with the child.
fn read_lines(stream: TcpStream) -> Receiver<serde_json::Result<PluginToHostMsg>> {
    let (sender, inbox) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if line.trim().is_empty() {
                continue;
            }
            if sender.send(read_message(&line)).is_err() {
                return;
            }
        }
    });
    inbox
}

/// One line as an execution session reads it: the last price of a
/// `quote_reference` is held to the exact reading too.
fn read_message(line: &str) -> serde_json::Result<PluginToHostMsg> {
    let message: PluginToHostMsg = serde_json::from_str(line)?;
    if matches!(message, PluginToHostMsg::QuoteReference { .. }) {
        serde_json::from_str::<ExecutionQuote>(line)?;
    }
    Ok(message)
}

fn accept_hello(
    hello: PluginToHostMsg,
    expected_id: &str,
    expected_secret: &str,
) -> Result<PluginExecution, Failure> {
    let PluginToHostMsg::Hello {
        protocol,
        plugin_id,
        secret,
        execution,
        ..
    } = hello
    else {
        return refused("the first message is not a hello");
    };
    if protocol != PLUGIN_PROTOCOL_VERSION_V1 {
        return refused(format!("unsupported protocol {protocol}"));
    }
    if plugin_id != expected_id {
        return refused(format!("the hello is from '{plugin_id}'"));
    }
    if secret != expected_secret {
        return refused("the secret does not match");
    }
    let Some(execution) = execution else {
        return refused("the hello declares no execution");
    };
    execution
        .validate()
        .map_err(|error| Failure::Refused(error.to_string()))?;
    Ok(execution)
}

/// 64 hexadecimal digits from the standard library's randomly seeded hasher:
/// enough to tell sessions of a test apart, not a secret for production.
fn secret() -> String {
    (0..4)
        .map(|_| format!("{:016x}", RandomState::new().build_hasher().finish()))
        .collect()
}

#[derive(Debug)]
struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct SecretFile(PathBuf);

impl SecretFile {
    fn create(dir: &Path, secret: &str) -> io::Result<Self> {
        let path = dir.join(format!("{}.secret", self::secret()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        let created = Self(path);
        file.write_all(secret.as_bytes())?;
        Ok(created)
    }
}

impl Drop for SecretFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
#[path = "fake_core_tests.rs"]
mod fake_core_tests;
