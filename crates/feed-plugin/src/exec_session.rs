//! One run of an execution plugin: started with the checks of a market-data
//! plugin, then typed messages both ways, in order.
//!
//! **Owner & contract:** [`exec_session`] returns the caller's end
//! ([`ExecSession`], without async) and the work, a future the caller runs on a
//! thread of its own. A session is one process and one connection, never
//! restarted here: each has its own channels and its own number, so what was
//! meant for one never reaches the next. A message either goes to the plugin or
//! the session ends and says so; a full channel ends it. No text or log line
//! made here repeats what the plugin wrote, which may name an account. Orders
//! are judged by the caller, `docs/plugins/EXECUTION.md` being the contract.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use quantick_sources::plugin::{
    ExecutionQuote, HostToPluginMsg, PluginCapabilityKind, PluginExecution, PluginManifest,
    PluginToHostMsg,
};
use tokio::sync::mpsc::error::{TryRecvError, TrySendError};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};
use tracing::{info, warn};

use crate::PluginError;
use crate::process_end::{may_still_run, within};
use crate::supervisor::{
    KILL_TIMEOUT, LaunchOptions, SHUTDOWN_GRACE_TIMEOUT, SHUTDOWN_WRITE_TIMEOUT, SessionReader,
    SessionTransport, SessionWriter, SupervisedProcess,
};

/// Messages that may wait for the plugin to read them.
pub const OUTGOING_CAPACITY: usize = 256;

/// Events that may wait for the caller to poll them.
pub const EVENT_CAPACITY: usize = 4_096;

/// How often the session sends `ping`. The caller sees each `pong`.
pub const PING_INTERVAL: Duration = Duration::from_secs(2);

/// Silence that ends an order session. A market-data one is given three times it.
pub const SILENCE_LIMIT_MS: i64 = 30_000;

/// How long an ending plugin is still heard: longer than [`end`] waits before it
/// kills the plugin.
const LAST_WORDS_TIMEOUT: Duration = Duration::from_secs(4);

/// Longer than any `type` of the protocol.
const MAX_KIND_LEN: usize = 32;

const CALLER_ENDED: &str = "the app ended the session";
const OUTGOING_FULL: &str = "the plugin does not read its messages: the channel to it is full";
const EVENTS_FULL: &str = "the app does not read the plugin's messages: their channel is full";

/// Numbers sessions across all plugins, so that no two share one.
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

/// What a session reports, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// The plugin passed every check. The first event, unless the start failed.
    Connected {
        /// What [`ExecSession::send`] asks for.
        session: u64,
        execution: PluginExecution,
    },
    /// Any message of the plugin but its `hello`, each `pong` included. Its
    /// fields are as sent: only the numbers were checked.
    Message(PluginToHostMsg),
    /// A line was refused and dropped, and a fill may have been in it.
    Refused {
        /// The `type` the line named, known or not. `None` when none could be
        /// read, so the line may have been of any type.
        kind: Option<String>,
        why: String,
    },
    /// The session ended or never started. The last event, reported once. Every
    /// order [`ExecSession::send`] took and no report showed as final is now
    /// unknown, never "not sent": it may be live.
    Disconnected {
        session: u64,
        reason: String,
        /// `false` when a process of this plugin may still run: it outlived its
        /// kill, or was killed without a wait, as when the caller drops the future.
        process_gone: bool,
    },
}

/// Why [`ExecSession::send`] took no message. The plugin never gets that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendRefused {
    #[error("the session this message was meant for has ended")]
    Ended,
    #[error("the channel to the plugin is full, so the session ends")]
    Full,
}

/// The caller's end of one session. Dropping it, or [`Self::end`], ends the session: what is
/// queued is sent within the grace time, then `shutdown`. That lets a queued
/// flatten or cancel out, and a queued entry too: nobody is left to hear what
/// became of it. A plugin sends nothing to the broker after `shutdown`, so a
/// flatten may cancel and not yet close: the caller keeps this until
/// `flatten_result` or 6 s, as the protocol asks. Once connected, a
/// caller may end a session to start afresh without a race: it drops this, waits
/// for the future to finish and only then starts the next, which shares nothing
/// with this one, and takes every order not reported final as unknown, because it
/// hears no more of this session.
#[derive(Debug)]
pub struct ExecSession {
    session: u64,
    outgoing: Option<mpsc::Sender<HostToPluginMsg>>,
    events: mpsc::Receiver<SessionEvent>,
    /// Ends the session at once, with the reason.
    stop: Option<oneshot::Sender<&'static str>>,
    /// The reason of the end. `None` once reported.
    ended: Option<oneshot::Receiver<(String, bool)>>,
}

impl ExecSession {
    /// Queue `msg` for the plugin of `session`, the number
    /// [`SessionEvent::Connected`] gave. After `Ok` the message is on its way until
    /// its order is reported final or [`SessionEvent::Disconnected`] arrives, which makes
    /// it unknown.
    ///
    /// # Errors
    ///
    /// Refuses a message for another session or an ended one, and the message
    /// that finds the channel full, which ends the session.
    pub fn send(&mut self, session: u64, msg: HostToPluginMsg) -> Result<(), SendRefused> {
        if session != self.session {
            return Err(SendRefused::Ended);
        }
        let Some(outgoing) = &self.outgoing else {
            return Err(SendRefused::Ended);
        };
        match outgoing.try_send(msg) {
            Ok(()) => Ok(()),
            Err(TrySendError::Closed(_)) => Err(SendRefused::Ended),
            Err(TrySendError::Full(_)) => {
                // The reason first: closing the channel also ends the session.
                if let Some(stop) = self.stop.take() {
                    let _ = stop.send(OUTGOING_FULL);
                }
                // No later message may pass the one just refused.
                self.outgoing = None;
                Err(SendRefused::Full)
            }
        }
    }

    /// End the session as dropping it does, and still hear it: its last words, then
    /// [`SessionEvent::Disconnected`].
    pub fn end(&mut self) {
        self.outgoing = None;
        self.stop = None;
    }

    /// The next event, if one is waiting. Never blocks.
    pub fn poll(&mut self) -> Option<SessionEvent> {
        match self.events.try_recv() {
            Ok(event) => Some(event),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let ended = self.ended.take()?.try_recv();
                let (reason, process_gone) =
                    ended.unwrap_or_else(|_| ("the session was stopped".to_owned(), false));
                Some(SessionEvent::Disconnected {
                    session: self.session,
                    reason,
                    process_gone,
                })
            }
        }
    }
}

/// Prepare a session with the plugin of `manifest`, installed in `install_dir`.
///
/// Nothing starts until the future runs, nor while an earlier process of the
/// plugin may still run: that start waits a moment and then fails. The future
/// finishes when the process has ended or outlived its kill. Dropping it instead
/// kills the process without a `shutdown`, and so does dropping the
/// [`ExecSession`] before the plugin connected: neither waits for the process to
/// be gone. A caller that starts the plugin again waits for
/// [`SessionEvent::Disconnected`] of a future that ran to its end.
pub fn exec_session(
    manifest: PluginManifest,
    install_dir: PathBuf,
    options: LaunchOptions,
) -> (ExecSession, impl Future<Output = ()> + Send + 'static) {
    let plugin_id = manifest.id.clone();
    let open = async move { open(&manifest, &install_dir, &options, KILL_TIMEOUT).await };
    session_over(plugin_id, open)
}

/// What a started plugin gives its session.
type Opened = (PluginExecution, SessionTransport, SupervisedProcess);

/// [`exec_session`] over the plugin that `open` starts.
pub(crate) fn session_over(
    plugin_id: String,
    open: impl Future<Output = Result<Opened, PluginError>> + Send + 'static,
) -> (ExecSession, impl Future<Output = ()> + Send + 'static) {
    let session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let (outgoing, to_send) = mpsc::channel(OUTGOING_CAPACITY);
    let (events_in, events) = mpsc::channel(EVENT_CAPACITY);
    let (stop, stopped) = oneshot::channel();
    let (ended_in, ended) = oneshot::channel();
    let work = async move {
        let reason = run(session, &plugin_id, open, to_send, &events_in, stopped).await;
        let process_gone = !may_still_run(&plugin_id);
        info!(%plugin_id, session, %reason, process_gone, "execution session ended");
        // Before the events close: `poll` reads it when they do.
        let _ = ended_in.send((reason, process_gone));
        drop(events_in);
    };
    let handle = ExecSession {
        session,
        outgoing: Some(outgoing),
        events,
        stop: Some(stop),
        ended: Some(ended),
    };
    (handle, work)
}

/// Run the session to its end and return the reason.
async fn run(
    session: u64,
    plugin_id: &str,
    open: impl Future<Output = Result<Opened, PluginError>>,
    mut to_send: mpsc::Receiver<HostToPluginMsg>,
    events: &mpsc::Sender<SessionEvent>,
    mut stop: oneshot::Receiver<&'static str>,
) -> String {
    let opened = tokio::select! {
        biased;
        // Dropping the unfinished start kills a process already launched.
        _ = &mut stop => return CALLER_ENDED.to_owned(),
        opened = open => opened,
    };
    let (execution, transport, mut process) = match opened {
        Ok(opened) => opened,
        Err(error) => return start_failure(error),
    };
    let (mut reader, mut writer) = transport.into_split();
    // The first event of an empty channel fits.
    let _ = events.try_send(SessionEvent::Connected { session, execution });

    let mut heard_all = false;
    let ended = tokio::select! {
        biased;
        reason = stopped(&mut stop) => Some(reason.to_owned()),
        ended = write(&mut writer, &mut to_send) => ended,
        reason = read(plugin_id, session, &mut reader, events) => {
            heard_all = true;
            Some(reason)
        }
    };
    // From here `send` refuses, and what was still queued is gone with it.
    drop(to_send);
    let reason = ended.unwrap_or_else(|| stop.try_recv().unwrap_or(CALLER_ENDED).to_owned());
    // A plugin may still say what became of an order. When reading itself ended
    // the session, a line may be lost, and a later one would hide the hole.
    let last_words = async {
        if !heard_all {
            let last = read(plugin_id, session, &mut reader, events);
            let _ = timeout(LAST_WORDS_TIMEOUT, last).await;
        }
    };
    tokio::join!(end(&mut process, writer), last_words);
    reason
}

/// Start the plugin and require execution in its manifest and its `hello`. An
/// earlier process of it has `limit` to be gone.
pub(crate) async fn open(
    manifest: &PluginManifest,
    install_dir: &Path,
    options: &LaunchOptions,
    limit: Duration,
) -> Result<Opened, PluginError> {
    let plugin_id = manifest.id.clone();
    let gone = || (!may_still_run(&plugin_id)).then_some(());
    if within(limit, gone).await.is_none() {
        return Err(PluginError::EarlierProcess { plugin_id });
    }
    if !manifest
        .capabilities
        .contains(&PluginCapabilityKind::Execution)
    {
        return Err(PluginError::NoExecution {
            plugin_id,
            place: "manifest",
        });
    }
    let (hello, transport, mut process) =
        SupervisedProcess::spawn_with(manifest, install_dir, options).await?;
    let refusal = match hello.execution {
        None => PluginError::NoExecution {
            plugin_id,
            place: "hello",
        },
        Some(execution) => match execution.validate() {
            Ok(()) => return Ok((execution, transport, process)),
            Err(error) => PluginError::Execution {
                plugin_id,
                rule: error.to_string(),
            },
        },
    };
    let (_reader, writer) = transport.into_split();
    end(&mut process, writer).await;
    Err(refusal)
}

/// Ask the plugin to end, and end it after the grace time.
async fn end(process: &mut SupervisedProcess, mut writer: SessionWriter) {
    let _ = timeout(
        SHUTDOWN_WRITE_TIMEOUT,
        writer.send(&HostToPluginMsg::Shutdown),
    )
    .await;
    // End of file asks the same of a plugin that missed the `shutdown`.
    drop(writer);
    process.wait_or_kill().await;
}

/// Wait for a reason to end at once. A dropped [`ExecSession`] gives none, and
/// bounds the time [`write`] has for what is queued.
async fn stopped(stop: &mut oneshot::Receiver<&'static str>) -> &'static str {
    match stop.await {
        Ok(reason) => reason,
        Err(_) => {
            sleep(SHUTDOWN_GRACE_TIMEOUT).await;
            CALLER_ENDED
        }
    }
}

/// Send the queued messages in order, and a `ping` now and then. Returns why it
/// cannot go on, or `None` once the caller closed the channel and it is empty.
async fn write(
    writer: &mut SessionWriter,
    to_send: &mut mpsc::Receiver<HostToPluginMsg>,
) -> Option<String> {
    let mut pings = interval(PING_INTERVAL);
    pings.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut seq = 0;
    loop {
        let msg = tokio::select! {
            msg = to_send.recv() => msg?,
            _ = pings.tick() => {
                seq += 1;
                HostToPluginMsg::Ping { seq }
            }
        };
        if let Err(error) = writer.send(&msg).await {
            return Some(error.to_string());
        }
    }
}

/// Report every line of the plugin until one cannot be, and return why.
async fn read(
    plugin_id: &str,
    session: u64,
    reader: &mut SessionReader,
    events: &mpsc::Sender<SessionEvent>,
) -> String {
    loop {
        let line = match reader.recv_line().await {
            Ok(Some(line)) => line,
            Ok(None) => return "the plugin closed the connection".to_owned(),
            Err(error) => return error.to_string(),
        };
        if line.trim_ascii().is_empty() {
            continue;
        }
        let event = event_of(&line);
        if let SessionEvent::Refused { kind, why } = &event {
            warn!(plugin_id, session, ?kind, %why, "refused a line of the execution plugin");
        }
        // Closed, the caller dropped the session: `write` ends it.
        if let Err(TrySendError::Full(_)) = events.try_send(event) {
            return EVENTS_FULL.to_owned();
        }
    }
}

/// The event of one line. A price the session trades by is read exactly, which
/// `quote_reference` alone does not do.
fn event_of(line: &[u8]) -> SessionEvent {
    let why = match serde_json::from_slice(line) {
        Ok(PluginToHostMsg::Hello { .. }) => "a second hello".to_owned(),
        Ok(quote @ PluginToHostMsg::QuoteReference { .. }) => {
            match serde_json::from_slice::<ExecutionQuote>(line) {
                Ok(exact) if exact.validate().is_ok() => return SessionEvent::Message(quote),
                Ok(_) => "a quote_reference with a bad symbol or a price not above zero".to_owned(),
                Err(error) => unreadable(&error),
            }
        }
        Ok(msg) => return SessionEvent::Message(msg),
        Err(error) => unreadable(&error),
    };
    SessionEvent::Refused {
        kind: kind_of(line),
        why,
    }
}

/// The `type` a refused line names. Only a word that could be one: a plugin may
/// have put anything there, an account too.
pub(crate) fn kind_of(line: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Named {
        r#type: String,
    }
    let kind = serde_json::from_slice::<Named>(line).ok()?.r#type;
    let is_word = kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
    (is_word && (1..=MAX_KIND_LEN).contains(&kind.len())).then_some(kind)
}

/// Where a line could not be read. The parser's own text repeats values of the
/// line.
fn unreadable(error: &serde_json::Error) -> String {
    format!(
        "a line that is no message of the protocol ({:?} error at column {})",
        error.classify(),
        error.column()
    )
}

/// The text of a failed start, without anything the plugin wrote.
fn start_failure(error: PluginError) -> String {
    match error {
        PluginError::InvalidMessage(error) => unreadable(&error),
        PluginError::UnexpectedFirstFrame { plugin_id, .. } => {
            format!("plugin '{plugin_id}' did not send its hello first")
        }
        PluginError::PluginIdMismatch { expected, .. } => {
            format!("the plugin's hello names another id than '{expected}'")
        }
        PluginError::StartOutlived(error) => start_failure(*error),
        other => other.to_string(),
    }
}
