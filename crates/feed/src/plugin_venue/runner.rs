//! The sessions of one plugin, one after the other: when each starts and ends.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use quantick_broker_plugin::ExecEvent;
use quantick_feed_plugin::{
    ExecEvent as Said, ExecSession, HostToPluginMsg, LaunchOptions, PluginManifest,
    PluginToHostMsg, exec_session, may_still_run,
};
use quantick_sources::plugin::{AccountName, OrderRole, OrderStatus};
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
/// A session this long was no failed start.
const HEALTHY_MS: i64 = 30_000;
/// Shorter ones in a row before the trader has to ask: each may be a log-in at the
/// broker, and a broker may lock an account that logs in again and again.
const SHORT_SESSIONS: u32 = 5;
/// How often a process that outlived its session is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// How long an unanswered exit keeps its session.
const ANSWER_MS: i64 = 6_000;
/// How long an exit that waits in the venue keeps it. The venue lets it go after 6 s,
/// on a tick that may come one gap later.
const LEAVES_MS: i64 = ANSWER_MS + LONGEST_GAP_MS;
/// What nothing asks a plugin to say again, so only a new session does.
const SAID_ONCE: [&str; 3] = ["exec_account", "exec_link", "exec_status"];

pub(super) const NUMBER_NOT_STORED: &str = "the last request number cannot be stored, so no new order goes out - an exit still does; check the disk of the app's data folder";
pub(super) const SESSION_ENDS: &str = "the session with the execution plugin is ending";
const WAS_SILENT: &str = "the execution plugin said nothing for 30 s, so its session was ended - it starts again only when you ask";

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

/// An exit, by what its answer names.
#[derive(Debug, PartialEq, Eq)]
enum Exit {
    Flatten(u64),
    Close(String),
}

impl Exit {
    fn sent(message: &HostToPluginMsg) -> Option<Self> {
        match message {
            HostToPluginMsg::Flatten { request, .. } => Some(Self::Flatten(*request)),
            HostToPluginMsg::OrderPlace(order) if order.role == OrderRole::Close => {
                Some(Self::Close(order.id.clone()))
            }
            _ => None,
        }
    }

    /// The one that `message` answers. A row that says `unknown` answers none.
    fn answered(message: &PluginToHostMsg) -> Option<Self> {
        match message {
            PluginToHostMsg::FlattenResult { request, .. } => Some(Self::Flatten(*request)),
            PluginToHostMsg::OrderReport(row) if row.status != OrderStatus::Unknown => {
                row.id.clone().map(Self::Close)
            }
            _ => None,
        }
    }
}

pub(super) struct Live {
    session: ExecSession,
    pub(super) connected: bool,
    pub(super) quiet_ms: i64,
    /// How long it lived, by the same measure as its silence.
    lived_ms: i64,
    seen_ms: i64,
    pub(super) ending: Option<Ending>,
    /// Which of [`SAID_ONCE`] it lost and did not say since.
    lost: BTreeSet<&'static str>,
    /// The exits without an answer, and [`Self::lived_ms`] when each was sent.
    exits: Vec<(Exit, i64)>,
    /// The same of when an exit began to wait in the venue, while one does.
    waits_since: Option<i64>,
    /// It was told to end, and takes nothing more.
    told: bool,
}

impl Live {
    fn pass_to(&mut self, now_ms: i64) {
        let gap = now_ms.saturating_sub(self.seen_ms);
        let gap = gap.clamp(0, LONGEST_GAP_MS);
        self.quiet_ms += gap;
        self.lived_ms += gap;
        self.seen_ms = now_ms;
    }

    /// Whether an exit has to leave or to be answered before the end.
    fn holds_an_exit(&self) -> bool {
        let within = |since: i64, ms| self.lived_ms - since < ms;
        self.exits.iter().any(|(_, sent)| within(*sent, ANSWER_MS))
            || self.waits_since.is_some_and(|at| within(at, LEAVES_MS))
    }

    /// An account the venue cannot take is as good as a lost line.
    fn note_said(&mut self, message: &PluginToHostMsg) {
        let (name, readable) = match message {
            PluginToHostMsg::ExecAccount {
                login,
                server,
                trade_mode,
                ..
            } => {
                let name = AccountName {
                    login: *login,
                    server: server.clone(),
                    trade_mode: *trade_mode,
                };
                ("exec_account", name.validate().is_ok())
            }
            PluginToHostMsg::ExecLink { .. } => ("exec_link", true),
            PluginToHostMsg::ExecStatus { .. } => ("exec_status", true),
            _ => return,
        };
        if readable {
            self.lost.remove(name);
        } else {
            self.lost.insert(name);
        }
    }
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
    pub(super) renewed: bool,
    /// Sessions in a row that ended by themselves before [`HEALTHY_MS`].
    short: u32,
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
            short: 0,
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
        let id = self.manifest.id.clone();
        std::thread::Builder::new()
            .name("quantick-plugin-exec".to_owned())
            .spawn(move || {
                runtime.block_on(work);
                // Another copy of the app knows of this process by the lock alone.
                while may_still_run(&id) {
                    std::thread::sleep(LOOK_EVERY);
                }
                drop(lock);
            })?;
        self.trouble = None;
        self.live = Some(Live {
            session,
            connected: false,
            quiet_ms: 0,
            lived_ms: 0,
            seen_ms: now_ms,
            ending: None,
            lost: BTreeSet::new(),
            exits: Vec::new(),
            waits_since: None,
            told: false,
        });
        Ok(())
    }

    /// Start again if this may, and say why not when it fails.
    pub(super) fn ask(&mut self, by_hand: bool) {
        if by_hand {
            self.renewed = false;
            self.short = 0;
            if let Some(live) = self.live.as_mut().filter(|live| !live.lost.is_empty()) {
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
        out.append(&mut self.parked);
        let Some(live) = &mut self.live else {
            if self.next == Next::AtOnce && self.is_time() {
                self.restart();
            }
            return;
        };
        // Here, so that no exit has to wait for the disk.
        self.numbers.keep_ahead(now_ms);
        live.pass_to(now_ms);
        while let Some(said) = live.session.poll() {
            live.quiet_ms = 0;
            let event = match said {
                Said::Connected { session, execution } => {
                    live.connected = true;
                    ExecEvent::Connected { session, execution }
                }
                Said::Message(message) => {
                    if let Some(answered) = Exit::answered(&message) {
                        live.exits.retain(|(exit, _)| *exit != answered);
                    }
                    live.note_said(&message);
                    ExecEvent::Message(Box::new(message))
                }
                Said::Refused { kind, .. } => {
                    let may_be = |name: &&str| kind.as_deref().is_none_or(|kind| kind == *name);
                    live.lost.extend(SAID_ONCE.into_iter().filter(may_be));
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
        if !live.lost.is_empty() && !self.renewed {
            live.ending.get_or_insert(Ending::Renewal);
        }
        if live.ending.is_some() && !live.holds_an_exit() {
            live.told = true;
            live.session.end();
        }
    }

    /// The session is over. Only a process known to be gone is followed unasked.
    fn ended(&mut self, reason: String, process_gone: bool) {
        let Some(live) = self.live.take() else {
            return;
        };
        let failed = live.ending.is_none() && live.lived_ms < HEALTHY_MS;
        self.short = if failed { self.short + 1 } else { 0 };
        self.next = match live.ending {
            Some(Ending::Owner) => Next::Nobody,
            Some(Ending::Silent) => Next::Trader,
            _ if !process_gone || !live.connected => Next::Trader,
            Some(Ending::Renewal) => Next::AtOnce,
            None if self.short >= SHORT_SESSIONS => Next::Trader,
            None => Next::Route,
        };
        self.renewed |= live.ending == Some(Ending::Renewal);
        self.trouble = Some(match live.ending {
            Some(Ending::Silent) => WAS_SILENT.to_owned(),
            None if self.short >= SHORT_SESSIONS => format!(
                "{reason} - {SHORT_SESSIONS} times in a row soon after it started, so it starts \
                 again only when you ask"
            ),
            _ => reason,
        });
    }

    /// Send `message`, its number stored first.
    pub(super) fn send(&mut self, session: u64, message: HostToPluginMsg) {
        let now_ms = (self.clock)();
        let exit = Exit::sent(&message);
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
            && let Some(exit) = exit
        {
            live.pass_to(now_ms);
            live.exits.push((exit, live.lived_ms));
        }
    }

    /// Without a session too: an exit pressed before the venue heard of its end
    /// would be dropped, and be in doubt for nothing.
    pub(super) fn takes_exits(&self) -> bool {
        self.live.as_ref().is_some_and(|live| !live.told)
    }

    pub(super) fn note_waiting(&mut self, exit_waits: bool) {
        let now_ms = (self.clock)();
        let Some(live) = &mut self.live else {
            return;
        };
        if exit_waits {
            live.pass_to(now_ms);
            live.waits_since.get_or_insert(live.lived_ms);
        } else {
            live.waits_since = None;
        }
    }

    pub(super) fn entry_block(&self) -> Option<&'static str> {
        if self.numbers.has_failed() {
            return Some(NUMBER_NOT_STORED);
        }
        let live = self.live.as_ref()?;
        live.ending.map(|_| SESSION_ENDS)
    }

    /// End for good, as soon as no exit waits to leave or for its answer.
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
