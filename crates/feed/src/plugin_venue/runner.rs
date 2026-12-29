//! The sessions of one plugin, one after the other: when each starts and ends.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use quantick_broker_plugin::ExecEvent;
use quantick_feed_plugin::{
    ExecEvent as Said, ExecSession, HostToPluginMsg, LaunchOptions, PluginManifest,
    PluginToHostMsg, exec_session,
};
use tokio::runtime::Builder;
use tracing::info;

use super::StartRefused;
use super::numbers::Numbers;

/// The time, in Unix milliseconds. A test moves its own.
pub(super) type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Silence that ends a session.
const SILENT_MS: i64 = 30_000;
/// The most that one gap between two polls adds to a silence: a window that stood
/// still, or a computer that slept, did not hear a plugin that spoke.
const LONGEST_GAP_MS: i64 = 1_000;
/// Between two starts that nobody asked for.
const START_EVERY_MS: i64 = 2_000;
/// How long an unanswered flatten keeps its session.
const FLATTEN_MS: i64 = 6_000;
/// What nothing asks a plugin to say again, so only a new session does.
const SAID_ONCE: [&str; 3] = ["exec_account", "exec_link", "exec_status"];

pub(super) const NUMBER_NOT_STORED: &str = "the last request number cannot be stored, so no new order goes out - an exit still does; check the disk of the app's data folder";
pub(super) const SESSION_ENDS: &str = "the session with the execution plugin is ending";
const WAS_SILENT: &str = "the execution plugin said nothing for 30 s, so its session was ended - open the route list to start it again";

/// Why a session is ended from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Silent,
    /// A line of [`SAID_ONCE`] was lost.
    Renewal,
    /// The connector ends, so no other follows.
    Owner,
}

/// What may start the next session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// A route that asks for its link again.
    Route,
    /// Nobody has to ask.
    AtOnce,
    Trader,
    Nobody,
}

pub(super) struct Live {
    session: ExecSession,
    thread: JoinHandle<()>,
    pub(super) connected: bool,
    pub(super) quiet_ms: i64,
    polled_ms: i64,
    pub(super) ending: Option<Ending>,
    /// It lost a line of [`SAID_ONCE`].
    lost_a_line: bool,
    /// The flattens without a result, and when each was sent.
    flattens: Vec<(u64, i64)>,
}

pub(super) struct Runner {
    manifest: PluginManifest,
    install_dir: PathBuf,
    options: LaunchOptions,
    clock: Clock,
    pub(super) numbers: Numbers,
    pub(super) live: Option<Live>,
    next: Next,
    pub(super) started_ms: i64,
    /// A lost line had its new session, and the trader asked for none since.
    renewed: bool,
    /// Why no session runs.
    pub(super) trouble: Option<String>,
    /// Heard while nobody polled the link.
    parked: Vec<ExecEvent>,
}

impl Runner {
    pub(super) fn new(
        (manifest, install_dir): (PluginManifest, PathBuf),
        options: LaunchOptions,
        clock: Clock,
        numbers: Numbers,
    ) -> Self {
        Self {
            manifest,
            install_dir,
            options,
            clock,
            numbers,
            live: None,
            next: Next::Trader,
            started_ms: 0,
            renewed: false,
            trouble: None,
            parked: Vec::new(),
        }
    }

    /// Start a session on a thread of its own. The caller knows that none runs.
    pub(super) fn start(&mut self) -> Result<(), StartRefused> {
        let now_ms = (self.clock)();
        self.started_ms = now_ms;
        self.numbers.settle(now_ms)?;
        let runtime = Builder::new_current_thread().enable_all().build()?;
        let (session, work) = exec_session(
            self.manifest.clone(),
            self.install_dir.clone(),
            self.options.clone(),
        );
        let lock = self.numbers.lock();
        let thread = std::thread::Builder::new()
            .name("quantick-plugin-exec".to_owned())
            .spawn(move || {
                runtime.block_on(work);
                drop(lock);
            })?;
        self.trouble = None;
        self.live = Some(Live {
            session,
            thread,
            connected: false,
            quiet_ms: 0,
            polled_ms: now_ms,
            ending: None,
            lost_a_line: false,
            flattens: Vec::new(),
        });
        Ok(())
    }

    /// Start again if this may, and say why not when it fails.
    pub(super) fn ask(&mut self, by_hand: bool) {
        if by_hand {
            self.renewed = false;
            if let Some(live) = self.live.as_mut().filter(|live| live.lost_a_line) {
                live.ending.get_or_insert(Ending::Renewal);
            }
        }
        let may = match self.next {
            Next::Route | Next::AtOnce => by_hand || self.is_time(),
            Next::Trader => by_hand,
            Next::Nobody => false,
        };
        if self.live.is_none() && may {
            self.restart();
        }
    }

    fn is_time(&self) -> bool {
        let since = (self.clock)().saturating_sub(self.started_ms);
        !(0..START_EVERY_MS).contains(&since)
    }

    fn restart(&mut self) {
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PLUGIN_EXEC_START_AGAIN",
            plugin_id = %self.manifest.id,
            "starting the execution plugin again"
        );
        if let Err(refused) = self.start() {
            self.trouble = Some(refused.to_string());
        }
    }

    /// Hear the session, and end or renew it when that is due.
    pub(super) fn advance(&mut self, out: &mut Vec<ExecEvent>) {
        let now_ms = (self.clock)();
        self.numbers.retry(now_ms);
        out.append(&mut self.parked);
        let Some(live) = &mut self.live else {
            if self.next == Next::AtOnce && self.is_time() {
                self.restart();
            }
            return;
        };
        let gap = now_ms.saturating_sub(live.polled_ms);
        live.quiet_ms += gap.clamp(0, LONGEST_GAP_MS);
        live.polled_ms = now_ms;
        while let Some(said) = live.session.poll() {
            live.quiet_ms = 0;
            let event = match said {
                Said::Connected { session, execution } => {
                    live.connected = true;
                    ExecEvent::Connected { session, execution }
                }
                Said::Message(message) => {
                    if let PluginToHostMsg::FlattenResult { request, .. } = &message {
                        live.flattens.retain(|(waits, _)| waits != request);
                    }
                    ExecEvent::Message(Box::new(message))
                }
                Said::Refused { kind, .. } => {
                    live.lost_a_line |=
                        (kind.as_deref()).is_none_or(|kind| SAID_ONCE.contains(&kind));
                    ExecEvent::Refused { kind }
                }
                Said::Disconnected {
                    reason,
                    process_gone,
                    ..
                } => {
                    out.push(ExecEvent::Disconnected);
                    self.ended(reason, process_gone);
                    return;
                }
            };
            out.push(event);
        }
        if live.connected && live.quiet_ms >= SILENT_MS {
            live.ending.get_or_insert(Ending::Silent);
        }
        if live.lost_a_line && !self.renewed {
            live.ending.get_or_insert(Ending::Renewal);
        }
        let waits =
            |(_, sent_ms): &(u64, i64)| (0..FLATTEN_MS).contains(&now_ms.saturating_sub(*sent_ms));
        if live.ending.is_some() && !live.flattens.iter().any(waits) {
            live.session.end();
        }
    }

    /// The session is over. Only a process known to be gone is followed unasked.
    fn ended(&mut self, reason: String, process_gone: bool) {
        let Some(live) = self.live.take() else {
            return;
        };
        // It said its last word, so there is nothing left to wait for.
        let _ = live.thread.join();
        self.next = match live.ending {
            Some(Ending::Owner) => Next::Nobody,
            Some(Ending::Silent) => Next::Trader,
            _ if !process_gone || !live.connected => Next::Trader,
            Some(Ending::Renewal) => Next::AtOnce,
            None => Next::Route,
        };
        self.renewed |= live.ending == Some(Ending::Renewal);
        self.trouble = Some(match live.ending {
            Some(Ending::Silent) => WAS_SILENT.to_owned(),
            _ => reason,
        });
    }

    /// Send `message`, its number stored first.
    pub(super) fn send(&mut self, session: u64, message: HostToPluginMsg) {
        let now_ms = (self.clock)();
        let flatten = match &message {
            HostToPluginMsg::Flatten { request, .. } => Some(*request),
            _ => None,
        };
        if let HostToPluginMsg::Flatten { request, .. }
        | HostToPluginMsg::OrderAmend { request, .. }
        | HostToPluginMsg::OrderCancel { request, .. }
        | HostToPluginMsg::ExecSnapshotRequest { request, .. } = &message
        {
            self.numbers.cover(*request, now_ms);
        }
        let Some(live) = &mut self.live else {
            return;
        };
        // A refused message needs no word: `Disconnected` follows.
        if live.session.send(session, message).is_ok()
            && let Some(request) = flatten
        {
            live.flattens.push((request, now_ms));
        }
    }

    pub(super) fn entry_block(&self) -> Option<&'static str> {
        if self.numbers.has_failed() {
            return Some(NUMBER_NOT_STORED);
        }
        let live = self.live.as_ref()?;
        live.ending.map(|_| SESSION_ENDS)
    }

    /// End for good, as soon as no flatten waits for its result.
    pub(super) fn begin_end(&mut self) {
        self.next = Next::Nobody;
        if let Some(live) = &mut self.live {
            live.ending = Some(Ending::Owner);
        }
    }

    /// Whether no session runs. Moves its end on, for a caller whose venue is not
    /// polled any more.
    pub(super) fn has_ended(&mut self) -> bool {
        let mut heard = Vec::new();
        self.advance(&mut heard);
        self.parked = heard;
        self.live.is_none()
    }
}
