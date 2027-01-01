//! Starting the MetaTrader bridge for the user, and saying so out loud.
//!
//! Selecting a MetaTrader feed should be one action. The pieces that make it
//! one live here, apart from the feed itself, because they are a different
//! job: the feed translates a *connected* bridge into trades, while this
//! module is about the minutes before that — finding the script, finding an
//! interpreter, launching it, and reporting what happened in words that mean
//! something to someone who has never opened a terminal.
//!
//! Three failures were only ever visible in a log file, and all three are
//! ordinary:
//!
//! - **quantick was not started from the repository.** `bridge_command`
//!   carries a relative path, and a double-clicked binary resolves it against
//!   whatever directory the shortcut chose. [`resolve_script`] therefore looks
//!   beside the executable and up its ancestors as well as in the working
//!   directory, so the same configuration works from either.
//! - **`python` is not what the interpreter is called.** Windows installs a
//!   `py` launcher and, on a machine with no Python at all, a stub `python.exe`
//!   that starts, prints a pointer to the Microsoft Store and exits.
//!   [`interpreter_candidates`] tries the plausible names in order — but only
//!   for the default command, since a configured one is an instruction, not a
//!   guess — and `no_python_behind` tells the stub from a real interpreter.
//! - **The bridge started and then stopped.** Its exit is not the interesting
//!   part; the JSON line it printed first is. Those lines are read, logged, and
//!   turned into [`FeedNotice`]s through [`quantick_feed_mt5::bridge_log`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use quantick_feed_mt5::bridge_log::{
    BridgeSeverity, TERMINAL_DOWN_CODES, TERMINAL_NOT_RUNNING, TERMINAL_NOT_RUNNING_GAVE_UP_STEP,
    TERMINAL_NOT_RUNNING_NEXT_STEP, report_for_line,
};
use quantick_feed_mt5::{BoundedLine, BoundedLineReader, MAX_LINE_BYTES};
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::mpsc;
use tracing::{info, warn};

use quantick_sources::config::{MetaTraderSettings, Mt5Endpoint};

use quantick_sources::feed_event::FeedNotice;
use quantick_sources::recovery::Recovery;

mod autostart;
use autostart::{Action, Autostart};
pub mod exec;

/// How long the autostart waits for a bridge that is already running before
/// launching its own. Long enough for an attached Expert Advisor's reconnect
/// cycle to notice the port, short enough that a cold start feels immediate.
const AUTOSTART_GRACE: Duration = Duration::from_secs(3);

/// Gap between autostart attempts. The common failure is a terminal still
/// starting up, which resolves in seconds.
const AUTOSTART_RETRY: Duration = Duration::from_secs(5);

/// How many times in a row the autostart may fail to keep a bridge up before
/// it stops trying. Every remaining failure (terminal closed, unknown symbol,
/// unknown server offset) needs a human, and retrying forever only buries the
/// line that says so. A bridge that connects resets the count, so this is a
/// budget for *consecutive* failures, not for the session.
const AUTOSTART_ATTEMPTS: u32 = 5;

/// How often the supervisor re-checks a bridge that is connected and healthy.
/// Only cost is one relaxed atomic load per interval.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// The program name that means "the bridge quantick ships with", and so the
/// only one whose interpreter quantick is allowed to second-guess.
const DEFAULT_INTERPRETER: &str = "python";

/// Interpreter names tried, in order, for the default command.
///
/// `py` is the launcher a standard Windows install puts on PATH, and it
/// resolves a real interpreter even when `python` is the Store stub.
const INTERPRETER_FALLBACKS: [&str; 2] = ["python", "py"];

/// The step for a failure that names none of its own.
const SETUP_GUIDE_STEP: &str = "See plugins/metatrader/bridge/README.md for this bridge's setup.";

/// What Windows' `python.exe` stub exits with when no Python is installed: the
/// shell's own code for a command it does not know.
const STORE_STUB_EXIT: i32 = 9009;

/// What the `py` launcher exits with when it finds no Python to launch, its
/// documented `RC_NO_PYTHON`.
const PY_LAUNCHER_NO_PYTHON_EXIT: i32 = 103;

/// How deep to climb from the executable looking for the repository layout.
/// `target/release/quantick-app.exe` needs three; one more absorbs a wrapper
/// directory without turning the search into a filesystem crawl.
const ANCESTOR_SEARCH_DEPTH: usize = 4;

/// The interpreters to try for `program`, most likely first.
///
/// Only the shipped default gets alternatives: someone who configured
/// `bridge_command` told quantick exactly what to run, and silently running
/// something else would be a worse failure than the honest one.
#[must_use]
pub fn interpreter_candidates(program: &str) -> Vec<String> {
    if program == DEFAULT_INTERPRETER {
        INTERPRETER_FALLBACKS
            .iter()
            .map(|p| (*p).to_string())
            .collect()
    } else {
        vec![program.to_string()]
    }
}

/// Whether `program` started and exited with `code` only to say that no Python
/// is installed behind it. The bridge itself exits with neither code, and any
/// other program's exit is its own.
fn no_python_behind(program: &str, code: Option<i32>) -> bool {
    matches!(
        (program, code),
        ("python" | "python3" | "py", Some(STORE_STUB_EXIT))
            | ("py", Some(PY_LAUNCHER_NO_PYTHON_EXIT))
    )
}

/// Split a bridge command's arguments (the program already taken off) into the
/// interpreter flags, the script and the script's own arguments.
///
/// The script is the first argument that neither starts with `-` nor is the
/// value of the flag before it (`-X dev`, `-W ignore`,
/// `--check-hash-based-pycs default`). `None` when that names no script file:
/// no such argument, `-m`, `-c`, `-`, `--`, or a long flag not listed here,
/// whose value could pass for the script.
#[must_use]
pub fn split_bridge_arguments(args: &[String]) -> Option<(&[String], &str, &[String])> {
    let mut at = 0;
    loop {
        let arg = args.get(at)?.as_str();
        if !arg.starts_with('-') {
            return Some((&args[..at], arg, &args[at + 1..]));
        }
        at += 1 + usize::from(flag_takes_next(arg)?);
    }
}

/// Whether the interpreter `flag` takes the next argument as its value; `None`
/// when no script can be told after it. Short flags may be joined (`-uX dev`)
/// and may carry their value (`-Xdev`), as Python reads them.
fn flag_takes_next(flag: &str) -> Option<bool> {
    if flag == "--check-hash-based-pycs" {
        return Some(true);
    }
    let letters = flag.strip_prefix('-')?;
    if letters.is_empty() || letters.starts_with('-') {
        return None;
    }
    // The `py` launcher's version choice: `-3`, `-3.12`, `-V:3.12`.
    if letters.starts_with(|c: char| c.is_ascii_digit()) || letters.starts_with("V:") {
        return Some(false);
    }
    match letters.find(['c', 'm', 'W', 'X']) {
        None => Some(false),
        Some(at) if letters[at..].starts_with(['c', 'm']) => None,
        Some(at) => Some(at + 1 == letters.len()),
    }
}

/// Where the scripts lived before they moved into their plugin's folder. Saved
/// configurations still name it; drop the mapping once none has to be read.
const OLD_SCRIPT_DIR: &str = "bridge/mt5/";
const SCRIPT_DIR: &str = "plugins/metatrader/bridge/";

/// `arg` in the new folder, when it names a script of the old one.
fn moved_script(arg: &str) -> Option<PathBuf> {
    let slashed = arg.replace('\\', "/");
    let (before, file) = slashed.rsplit_once(OLD_SCRIPT_DIR)?;
    let whole_name = before.is_empty() || before.ends_with('/');
    whole_name.then(|| PathBuf::from(format!("{before}{SCRIPT_DIR}{file}")))
}

/// Find the bridge script named by `arg`, looking beside the executable and
/// then in `roots` in order.
///
/// A path naming the old script folder also finds the script in the new one.
/// The file as written wins, except beside the executable: there the shipped
/// one wins over what an update left behind.
///
/// An absolute path is taken as given (present or not — reporting "not found"
/// for the path someone explicitly wrote is clearer than searching elsewhere
/// and running a different file). A relative one is resolved first against the
/// executable's own folder, so an installed copy runs the scripts it shipped
/// with whatever folder it was started from. It is then resolved against each
/// root and, for every root, against its ancestors: a binary in
/// `target/release` is three levels below the repository's `plugins/` folder.
#[must_use]
pub fn resolve_script(arg: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let written = Path::new(arg);
    let moved = moved_script(arg);
    if written.is_absolute() {
        let found = [Some(written), moved.as_deref()];
        return found
            .into_iter()
            .flatten()
            .find(|path| path.exists())
            .map(Path::to_path_buf);
    }
    resolve_relative(
        written,
        moved.as_deref(),
        executable_dir().as_deref(),
        roots,
    )
}

/// The search order of [`resolve_script`] for a relative path.
fn resolve_relative(
    written: &Path,
    moved: Option<&Path>,
    exe_dir: Option<&Path>,
    roots: &[PathBuf],
) -> Option<PathBuf> {
    let shipped = exe_dir
        .into_iter()
        .flat_map(|dir| [moved, Some(written)].map(|path| path.map(|path| dir.join(path))));
    let climbed = roots
        .iter()
        .flat_map(|root| root.ancestors().take(ANCESTOR_SEARCH_DEPTH))
        .flat_map(|base| [Some(written), moved].map(|path| path.map(|path| base.join(path))));
    shipped
        .chain(climbed)
        .flatten()
        .find(|candidate| candidate.is_file())
}

/// The folder holding the running executable.
fn executable_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()?
        .parent()
        .map(Path::to_path_buf)
}

/// What the remembered broker clock is called on the shelf.
const CLOCK_CACHE_FILE: &str = "mt5-clock.json";

/// The file the broker's measured clock offset is remembered in.
///
/// The offset is a fact about the trader's terminal, so it lives with the
/// trader's other files rather than inside whichever checkout happened to
/// launch the bridge. It has to outlive a source tree: outside market hours
/// there is no fresh tick to measure from, and an export with no remembered
/// offset refuses to run — so a cache that moves with the code turns "download
/// yesterday's session" into a coin flip decided by the working directory.
///
/// `shelf` is that folder, handed in by the application rather than looked up
/// here: which directory holds the trader's files is a question about the
/// installation, and this crate knows about feeds. `None` — the platform
/// reports no documents folder — gives `None` back, and the scripts then keep
/// their own legacy default, which is the honest old behaviour rather than an
/// invented path.
#[must_use]
pub fn clock_cache_path(shelf: Option<&Path>) -> Option<PathBuf> {
    shelf.map(|shelf| shelf.join(CLOCK_CACHE_FILE))
}

/// The directories a bridge script is looked for under, with their ancestors,
/// when it is not beside the executable ([`resolve_script`] looks there
/// first): the working directory (how the repo runs it), then the directory
/// holding the executable (a build started from elsewhere).
#[must_use]
pub fn default_search_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Some(exe_dir) = executable_dir().filter(|exe_dir| !roots.contains(exe_dir)) {
        roots.push(exe_dir);
    }
    roots
}

/// Everything the supervisor needs that is not configuration.
pub struct Supervision {
    /// The instrument the bridge is asked to stream.
    pub symbol: String,
    /// Where the feed is listening for it, already resolved for this symbol
    /// (see [`MetaTraderSettings::endpoint_for`]). The bridge is launched with
    /// this port rather than one derived here a second time: a bridge dialing
    /// a different port than the feed bound is a chart that never fills, and
    /// deriving it twice is how that happens.
    pub endpoint: Mt5Endpoint,
    /// Whether a bridge is feeding us **right now** — set by the feed on
    /// hello, cleared when the session is lost.
    ///
    /// "Right now" rather than "ever": an already-running bridge (or an
    /// attached Expert Advisor) is never fought, and a terminal that restarts
    /// mid-session is picked back up instead of leaving the chart frozen.
    pub connected: Arc<AtomicBool>,
    /// Where user-facing reports go.
    pub notices: mpsc::Sender<FeedNotice>,
    /// What this supervisor and the feed both know about the notice on the
    /// tab, so neither papers over what the other said.
    pub latch: Arc<NoticeLatch>,
    /// The trader's own files directory, in which the broker's measured clock
    /// offset is remembered (see [`clock_cache_path`]). Handed in by the
    /// application; `None` where the platform reports no documents folder.
    pub clock_cache_dir: Option<PathBuf>,
}

/// What the bridge supervisor and the feed both know about the notice the
/// tab shows, so that neither papers over what the other said.
///
/// The two speak on one channel and never see each other's lines. A closed
/// terminal is the case that needs this: the bridge says so and exits, the
/// feed then sees the session drop and says "reconnecting", and the
/// supervisor launches a fresh bridge and says "starting" — each true, and
/// each burying the one line that tells the trader what to do. So a terminal
/// that is down, or a bridge script that is not there, stays the notice until a
/// bridge attaches, and a step that finishes clears only what it put up itself.
#[derive(Debug, Default)]
pub struct NoticeLatch {
    /// The notice that stays up until a session connects.
    held: std::sync::Mutex<Option<FeedNotice>>,
    /// Attention notices raised so far: a step that wants to clear its own
    /// notice reads this before and after to know whether it still owns it.
    attentions: AtomicU64,
    /// The contract the latest attention of this launch attempt said the
    /// terminal does not list: what the supervisor's give-up is about.
    unlisted: std::sync::Mutex<Option<String>>,
}

impl NoticeLatch {
    /// An attention notice is going out; `held` when it must stay up until a
    /// session connects, `unlisted` the contract it says the terminal does
    /// not list.
    pub(crate) fn raise(&self, held: Option<FeedNotice>, unlisted: Option<String>) {
        self.attentions.fetch_add(1, Ordering::AcqRel);
        if held.is_some() {
            *lock(&self.held) = held;
        }
        self.set_unlisted(unlisted);
    }

    /// The contract the latest attention said is not listed, if it said so.
    pub(crate) fn unlisted(&self) -> Option<String> {
        lock(&self.unlisted).clone()
    }

    fn set_unlisted(&self, unlisted: Option<String>) {
        *lock(&self.unlisted) = unlisted;
    }

    /// The notice that must stay up until a session connects, if any.
    pub(crate) fn held(&self) -> Option<FeedNotice> {
        lock(&self.held).clone()
    }

    /// The held notice to say again once the port is open. Never a closed
    /// terminal's: the supervisor may have said something newer since, such as
    /// that it gave up. A missing script is the last thing it says.
    pub(crate) fn repeat_when_waiting(&self) -> Option<FeedNotice> {
        self.held().filter(|held| *held != terminal_not_running())
    }

    /// How many attention notices have been raised, for [`Self::raise`]'s
    /// before-and-after reading.
    pub(crate) fn attentions(&self) -> u64 {
        self.attentions.load(Ordering::Acquire)
    }

    /// What reaches the tab for a connection or progress `notice` from
    /// either speaker. A held notice stays until a session connects — which a
    /// bridge only does once attached to a running terminal: "reconnecting"
    /// still moves the transport state and is put back under the one line the
    /// trader can act on, and progress or a clear is not said at all.
    /// Attention notices go through [`Self::raise`] instead.
    pub(crate) fn admit(&self, notice: FeedNotice) -> Vec<FeedNotice> {
        if notice == FeedNotice::Connected {
            *lock(&self.held) = None;
            self.set_unlisted(None);
        }
        let Some(held) = self.held() else {
            return vec![notice];
        };
        match notice {
            FeedNotice::Connected | FeedNotice::Attention { .. } => vec![notice],
            FeedNotice::Reconnecting { .. } => vec![notice, held],
            FeedNotice::Working { .. } | FeedNotice::Clear => Vec::new(),
        }
    }
}

/// `slot`'s value; a panic elsewhere never makes a notice unreadable.
fn lock<T>(slot: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The notice for a terminal that cannot be reached, word for word what the
/// bridge's own report says.
fn terminal_not_running() -> FeedNotice {
    FeedNotice::attention(TERMINAL_NOT_RUNNING, TERMINAL_NOT_RUNNING_NEXT_STEP)
}

/// Launch a bridge when nothing else is feeding us, and keep it alive.
///
/// Deliberately passive at the start: a bridge that is already running, or an
/// Expert Advisor attached to a chart, gets the grace period to dial in. Only
/// silence triggers a launch.
///
/// Then it stays. The supervisor outlives any single bridge, because the
/// terminal underneath can restart in the middle of a session — watching a
/// healthy bridge costs one atomic load every [`WATCH_INTERVAL`], and it is
/// what brings the chart back without the user noticing. It gives up only
/// after [`AUTOSTART_ATTEMPTS`] *consecutive* failures, which means the setup
/// is wrong rather than the terminal briefly away, and says so.
pub async fn supervise(settings: MetaTraderSettings, sup: Supervision) {
    let Some(mut launcher) = BridgeLauncher::prepare(&settings, &sup).await else {
        return;
    };
    let symbol = sup.symbol.as_str();
    let mut machine = Autostart::new(AUTOSTART_ATTEMPTS);
    let mut cause = None;
    let mut action = machine.poll(sup.connected.load(Ordering::Relaxed));
    loop {
        action = match action {
            Action::Watch { announce } => {
                if announce {
                    info!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "MT5_BRIDGE_AUTOSTART_NOT_NEEDED",
                        symbol = %symbol,
                        action = "watch_running_bridge",
                        "a bridge is connected; quantick leaves it alone and watches"
                    );
                }
                tokio::time::sleep(WATCH_INTERVAL).await;
                machine.poll(sup.connected.load(Ordering::Relaxed))
            }
            Action::Grace => {
                tokio::time::sleep(AUTOSTART_GRACE).await;
                // Whoever we were waiting for may have arrived while we waited
                // — which is the point of waiting.
                machine.poll(sup.connected.load(Ordering::Relaxed))
            }
            Action::Launch { attempt } => {
                cause = launcher.run(attempt).await;
                machine.bridge_down()
            }
            Action::Backoff => {
                tokio::time::sleep(AUTOSTART_RETRY).await;
                machine.poll(sup.connected.load(Ordering::Relaxed))
            }
            Action::GiveUp => break,
        };
    }

    warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MT5_BRIDGE_AUTOSTART_GAVE_UP",
        symbol = %symbol,
        attempts = AUTOSTART_ATTEMPTS,
        action = "wait_for_manual_bridge",
        "the bridge would not stay up; read its own log lines above for the reason"
    );
    let notice = gave_up(cause, sup.latch.unlisted());
    let _ = sup.notices.send(notice).await;
}

/// The supervisor's give-up. The tab keeps only the newest notice, so this one
/// repeats what ended the last attempt (`cause`) and its step, and names the
/// contract that attempt said is not listed.
fn gave_up(cause: Option<FeedNotice>, unlisted: Option<String>) -> FeedNotice {
    let (headline, step) = match cause {
        Some(FeedNotice::Attention {
            headline,
            next_step,
            ..
        }) => (headline, next_step),
        _ => (
            "the MetaTrader bridge would not stay running".to_owned(),
            SETUP_GUIDE_STEP.to_owned(),
        ),
    };
    // The one step that says quantick keeps retrying, which stops being true.
    let step = if step == TERMINAL_NOT_RUNNING_NEXT_STEP {
        TERMINAL_NOT_RUNNING_GAVE_UP_STEP
    } else {
        step.as_str()
    };
    let button = Recovery::Reconnect.label();
    FeedNotice::attention(
        headline,
        format!(
            "quantick stopped retrying after {AUTOSTART_ATTEMPTS} failed attempts. Fix this, \
             then press {button}. {step}"
        ),
    )
    .with_unlisted(unlisted)
}

/// Everything one launch attempt needs, resolved once before the first.
///
/// The setup failures — no dial address, no command, no script — are decided
/// in [`BridgeLauncher::prepare`] and reported there, because five launch
/// attempts will not fix them. What remains per attempt is spawning an
/// interpreter and listening to it until it exits.
struct BridgeLauncher<'a> {
    symbol: &'a str,
    host: &'a str,
    port: u16,
    /// Named apart from `port` rather than shadowing it: this is the
    /// command-line argument, and a reader (or a log field) silently changing
    /// from u16 to String is exactly the kind of thing shadowing hides.
    port_arg: String,
    /// The bridge command's arguments, the script already resolved.
    args: Vec<String>,
    /// The interpreters to try, in order. One that ran moves to the front, so
    /// a retry does not re-probe the ones not installed on this machine.
    candidates: Vec<String>,
    /// Where to remember the broker clock the bridge measures, so the next
    /// export finds it whatever folder that export runs from.
    clock_cache: Option<PathBuf>,
    notices: &'a mpsc::Sender<FeedNotice>,
    latch: &'a NoticeLatch,
}

impl<'a> BridgeLauncher<'a> {
    /// Resolve the dial address, the command and the script, or report why
    /// no bridge can be started and return `None`.
    async fn prepare(settings: &'a MetaTraderSettings, sup: &'a Supervision) -> Option<Self> {
        let symbol = sup.symbol.as_str();
        let Some((host, port)) = sup.endpoint.dial.as_ref() else {
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_BRIDGE_AUTOSTART_SKIPPED",
                symbol = %symbol,
                listen_addr = %sup.endpoint.listen_addr,
                action = "wait_for_manual_bridge",
                "cannot derive a dial address from listen_addr; not starting a bridge"
            );
            return None;
        };
        let Some((program, extra)) = settings.bridge_command.split_first() else {
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_BRIDGE_AUTOSTART_SKIPPED",
                symbol = %symbol,
                action = "wait_for_manual_bridge",
                "bridge_command is empty; not starting a bridge"
            );
            return None;
        };
        // The script argument is resolved once, up front: a path that does not
        // exist is a setup problem to report, not something five launch
        // attempts will fix.
        let roots = default_search_roots();
        let mut args: Vec<String> = extra.to_vec();
        if !extra.is_empty() {
            let Some((flags, script, _)) = split_bridge_arguments(extra) else {
                report_no_script_named(sup).await;
                return None;
            };
            let Some(found) = resolve_script(script, &roots) else {
                report_missing_script(script, &roots, sup).await;
                return None;
            };
            args[flags.len()] = found.to_string_lossy().into_owned();
        }
        Some(Self {
            symbol,
            host: host.as_str(),
            port: *port,
            port_arg: port.to_string(),
            args,
            candidates: interpreter_candidates(program),
            clock_cache: clock_cache_path(sup.clock_cache_dir.as_deref()),
            notices: &sup.notices,
            latch: &sup.latch,
        })
    }

    /// One launch attempt, start to exit. Returns when the bridge could not be
    /// started or has exited — either way, a failure the supervisor counts —
    /// with the notice that told the user why.
    async fn run(&mut self, attempt: u32) -> Option<FeedNotice> {
        // What an earlier attempt reported is not this attempt's failure.
        self.latch.set_unlisted(None);
        // A terminal that is down stays the notice: a fresh bridge's attach
        // is what says whether it is back.
        for notice in self
            .latch
            .admit(FeedNotice::working("starting the MetaTrader bridge"))
        {
            let _ = self.notices.send(notice).await;
        }
        for index in 0..self.candidates.len() {
            let Some(mut child) = self.spawn(index, attempt) else {
                continue;
            };
            // Whether the bridge explained itself before exiting. When it did,
            // the exit needs no second message: the reason is already on screen.
            let explained = match child.stderr.take() {
                Some(stderr) => self.listen(stderr).await,
                None => None,
            };
            let status = child.wait().await;
            let code = status.as_ref().ok().and_then(|s| s.code());
            if explained.is_none() && no_python_behind(&self.candidates[index], code) {
                self.log_absent(index);
                continue;
            }
            self.candidates.swap(0, index);
            warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "MT5_BRIDGE_EXITED",
                symbol = %self.symbol,
                attempt,
                max_attempts = AUTOSTART_ATTEMPTS,
                status = ?status.as_ref().map(|s| s.code()),
                explained = explained.is_some(),
                action = "retry_after_backoff",
                "the bridge quantick started has exited"
            );
            let unexplained = exit_notice(explained.is_some(), code);
            if let Some(notice) = &unexplained {
                let _ = self.notices.send(notice.clone()).await;
            }
            return unexplained.or(explained);
        }
        Some(self.report_no_interpreter().await)
    }

    /// Start the bridge with the candidate at `index`; `None`, logged, when it
    /// cannot be started.
    fn spawn(&self, index: usize, attempt: u32) -> Option<Child> {
        let program = &self.candidates[index];
        match self.command(program).spawn() {
            Ok(spawned) => {
                info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_BRIDGE_SPAWNED",
                    symbol = %self.symbol,
                    program = %program,
                    pid = spawned.id(),
                    attempt,
                    host = self.host,
                    port = self.port,
                    "started a bridge for this feed"
                );
                return Some(spawned);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => self.log_absent(index),
            Err(error) => {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_BRIDGE_SPAWN_FAILED",
                    symbol = %self.symbol,
                    program = %program,
                    attempt,
                    %error,
                    action = "try_next_candidate",
                    "could not start the bridge"
                );
            }
        }
        None
    }

    /// The candidate at `index` is not on PATH, or has no Python behind it.
    fn log_absent(&self, index: usize) {
        info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_BRIDGE_INTERPRETER_ABSENT",
            symbol = %self.symbol,
            program = %self.candidates[index],
            action = "try_next_candidate",
            "no such interpreter on this machine"
        );
    }

    /// The bridge command line for one interpreter.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .args(&self.args)
            .arg("--symbol")
            .arg(self.symbol)
            .arg("--host")
            .arg(self.host)
            .arg("--port")
            .arg(&self.port_arg);
        if let Some(cache) = self.clock_cache.as_ref() {
            command.arg("--clock-cache").arg(cache);
        }
        command
            .stdin(Stdio::null())
            // Read rather than inherit: the same lines still reach the log
            // (one story, one place), and they also become something the chart
            // can show.
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        quantick_feed_plugin::hide_console(command.as_std_mut());
        command
    }

    /// Read the bridge's stderr until it closes, forwarding every line.
    /// Returns the notice of the line that explained the exit that follows.
    async fn listen(&self, stderr: ChildStderr) -> Option<FeedNotice> {
        let mut explained = None;
        // Bounded rather than `AsyncBufReadExt::lines`, which buffers a line
        // with no newline in it forever. The same reader guards the socket
        // path for the same reason (PR #59); a bridge is a local process, but
        // `bridge_command` is configuration, and a runaway one must not be
        // able to grow the chart's memory without limit.
        let mut lines = BoundedLineReader::new(stderr);
        loop {
            match lines.next_line().await {
                Ok(BoundedLine::Line(line)) => {
                    explained = forward_bridge_line(&line, self.symbol, self.notices, self.latch)
                        .await
                        .or(explained);
                }
                Ok(BoundedLine::Eof) => break,
                // Neither of these ends the reading: the bridge is alive and
                // its next line may be the one that matters. They are logged
                // rather than dropped, because "every line reaches the log" is
                // only true if the unreadable ones say so too.
                Ok(BoundedLine::TooLong) => warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_BRIDGE_LINE_TOO_LONG",
                    symbol = %self.symbol,
                    max_bytes = MAX_LINE_BYTES as u64,
                    action = "skip_line_keep_reading",
                    "a bridge log line exceeded the cap and was skipped"
                ),
                Ok(BoundedLine::NotUtf8 { len }) => warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "MT5_BRIDGE_LINE_NOT_UTF8",
                    symbol = %self.symbol,
                    bytes = len,
                    action = "skip_line_keep_reading",
                    "a bridge log line was not valid UTF-8 and was skipped"
                ),
                Err(error) => {
                    warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "MT5_BRIDGE_STDERR_READ_FAILED",
                        symbol = %self.symbol,
                        %error,
                        action = "stop_reading_wait_for_exit",
                        "could not read the bridge's output"
                    );
                    break;
                }
            }
        }
        explained
    }

    async fn report_no_interpreter(&self) -> FeedNotice {
        let tried = self.candidates.join(" or ");
        let notice = FeedNotice::attention(
            "quantick could not start the MetaTrader bridge",
            format!(
                "No Python interpreter was found (tried {tried}). Install Python \
                 and the MetaTrader5 package, then reconnect."
            ),
        );
        let _ = self.notices.send(notice.clone()).await;
        warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_BRIDGE_NO_INTERPRETER",
            symbol = %self.symbol,
            tried = %tried,
            action = "retry_after_backoff",
            "no interpreter could be started"
        );
        notice
    }
}

/// Say that `bridge_command` names no script file, in the log and on the chart,
/// where it stays until a bridge started by hand connects. The command itself is
/// not quoted: configuration evidence redacts it.
async fn report_no_script_named(sup: &Supervision) {
    warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MT5_BRIDGE_NO_SCRIPT_NAMED",
        symbol = %sup.symbol,
        action = "wait_for_manual_bridge",
        "bridge_command names no script file; not starting a bridge"
    );
    let notice = FeedNotice::attention(
        "The MetaTrader bridge command names no script",
        "Write bridge_command in your configuration as the interpreter, its flags, then the \
         script file (not -m or -c), and restart quantick.",
    );
    sup.latch.raise(Some(notice.clone()), None);
    let _ = sup.notices.send(notice).await;
}

/// Say where the bridge script was looked for, in the log and on the chart,
/// where it stays until a bridge started by hand connects.
async fn report_missing_script(script: &str, roots: &[PathBuf], sup: &Supervision) {
    let looked_in = roots
        .iter()
        .map(|root| root.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "MT5_BRIDGE_SCRIPT_NOT_FOUND",
        symbol = %sup.symbol,
        script = %script,
        looked_in = %looked_in,
        action = "wait_for_manual_bridge",
        "cannot find the bridge script; not starting a bridge"
    );
    // An absolute path is looked for nowhere else.
    let searched = if Path::new(script).is_absolute() {
        String::new()
    } else {
        format!(" in and above: {looked_in}")
    };
    let button = Recovery::Reconnect.label();
    let notice = FeedNotice::attention(
        "The MetaTrader bridge script was not found",
        format!(
            "Looked for {script}{searched}. The Windows package has it in \
             plugins/metatrader/bridge beside the app, a source checkout at the same place under \
             its root. Restore it and press {button}, or correct bridge_command in your \
             configuration and restart quantick."
        ),
    );
    sup.latch.raise(Some(notice.clone()), None);
    let _ = sup.notices.send(notice).await;
}

/// What to tell the user about a bridge that exited, given whether it already
/// explained itself and the exit code it left behind.
///
/// A bridge that named its own problem needs no second message — the reason is
/// already on screen, and replacing it with a generic one would *lose*
/// information. Only silence needs covering.
#[must_use]
fn exit_notice(explained: bool, code: Option<i32>) -> Option<FeedNotice> {
    if explained {
        return None;
    }
    Some(FeedNotice::attention(
        "the MetaTrader bridge stopped",
        match code {
            Some(code) => format!(
                "It exited with code {code} without saying why. Check that MetaTrader 5 \
                 is running and logged in."
            ),
            None => "It stopped without saying why. Check that MetaTrader 5 is running \
                     and logged in."
                .to_owned(),
        },
    ))
}

/// Log one line a bridge process printed. Every line reaches the log
/// verbatim, recognized or not: a Python traceback is exactly the case where
/// hiding the unknown would hurt.
fn log_bridge_line(event_code: &'static str, symbol: &str, line: &str) {
    info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code,
        symbol = %symbol,
        line = %line,
        "bridge output"
    );
}

/// Log one bridge stderr line and, when it means something to a person, send
/// it on as a notice. Returns that notice when the line is one the bridge stops
/// after — i.e. when it explains an exit that follows.
async fn forward_bridge_line(
    line: &str,
    symbol: &str,
    notices: &mpsc::Sender<FeedNotice>,
    latch: &NoticeLatch,
) -> Option<FeedNotice> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    log_bridge_line("MT5_BRIDGE_SAID", symbol, trimmed);
    let report = report_for_line(trimmed)?;
    let terminal_down = TERMINAL_DOWN_CODES.contains(&report.event_code.as_str());
    if terminal_down {
        warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "MT5_TERMINAL_NOT_RUNNING",
            symbol = %symbol,
            bridge_code = %report.event_code,
            action = "notify_user",
            "the bridge cannot reach a running MetaTrader 5 terminal"
        );
    }
    let ends_session = report.ends_session;
    let notice = match report.severity {
        BridgeSeverity::Progress => FeedNotice::working(report.headline),
        BridgeSeverity::Attention => FeedNotice::attention(
            report.headline,
            report
                .next_step
                .unwrap_or_else(|| SETUP_GUIDE_STEP.to_owned()),
        )
        .with_unlisted(report.unlisted_symbol),
    };
    if matches!(notice, FeedNotice::Attention { .. }) {
        latch.raise(
            terminal_down.then(terminal_not_running),
            notice.unlisted_symbol().map(str::to_owned),
        );
    }
    let _ = notices.send(notice.clone()).await;
    // Not "did this need the user" — a symbol without a book needs the user
    // and keeps streaming. Only a line the bridge stops after can explain the
    // exit that follows it.
    ends_session.then_some(notice)
}

#[cfg(test)]
#[path = "mt5_bridge_tests.rs"]
mod mt5_bridge_tests;
