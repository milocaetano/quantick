//! Downloading a replay session: a provider's `[replay]` command, run once per
//! question and never over its live session, so a download cannot stall a chart
//! being traded on.
//!
//! [`ManifestSource::arguments`] is pure; only [`run`] touches a process. Its
//! stderr speaks [`ReplayAnswer`].

use quantick_engine::invariant::Invariant;
use quantick_plugin_host::{DATA_DIR_ENV, MAX_LINE_BYTES};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use quantick_replay::download_selection::DayTemplate;
use quantick_sources::plugin::{PluginManifest, ReplayAnswer};

use crate::mt5_bridge;

/// Trading days of context offered by default.
///
/// A trader asked for "the day before" and every trader asked for more than
/// one: a week of sessions is what makes a gap, a level or a range legible
/// before the tape starts. Cheap, too — a week of minute candles is under a
/// megabyte against tens for the tape.
pub const DEFAULT_CONTEXT_SESSIONS: u32 = 5;

/// Whether a trader who has never said otherwise gets the day before.
///
/// On. The run-up above it is broker candles, and the panel says in as many
/// words that they carry no order flow — so a rehearsed open had nothing to
/// read behind it, which is the report this exists to answer. A trader who
/// wants one day unticks it once and the workspace remembers.
///
/// A `const` rather than a line in a TOML, following the run-up default above
/// it: the trader's own answer lives in their workspace file the moment they
/// give one, and this is only what is true before they have.
pub const DEFAULT_JOIN_DAY_BEFORE: bool = true;

/// What one download is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadRequest {
    /// Instrument as the provider names it, e.g. `WINQ26`.
    pub symbol: String,
    /// Session day to fetch the tape for, `YYYY-MM-DD`. `None` asks only which
    /// days are available.
    pub day: Option<String>,
    /// Trading days of minute candles to fetch before `day`.
    pub context_sessions: u32,
    /// Replay folder to write into.
    pub out_dir: PathBuf,
    /// What the user answered to the source's questions, as `(key, value)`.
    pub answers: Vec<(String, String)>,
}

impl DownloadRequest {
    /// Whether this only asks what is available, writing nothing.
    #[must_use]
    pub fn is_probe(&self) -> bool {
        self.day.is_none()
    }

    /// What every day of a several-day download shares, frozen from this
    /// request so a field edited mid-queue never reaches a later day.
    #[must_use]
    pub fn template(&self) -> DayTemplate {
        DayTemplate {
            symbol: self.symbol.clone(),
            context_sessions: self.context_sessions,
            answers: self.answers.clone(),
            out_dir: self.out_dir.clone(),
        }
    }

    /// One day of a several-day download, asked with its frozen template.
    #[must_use]
    pub fn for_day(template: &DayTemplate, day: String) -> Self {
        Self {
            symbol: template.symbol.clone(),
            day: Some(day),
            context_sessions: template.context_sessions,
            out_dir: template.out_dir.clone(),
            answers: template.answers.clone(),
        }
    }
}

/// Why a download could not be started at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadError {
    /// The exporter script was not found next to the app or the repository.
    ScriptMissing {
        /// What was looked for.
        looked_for: String,
    },
    /// No interpreter could be launched.
    NoInterpreter {
        /// The names that were tried.
        tried: String,
    },
    /// The provider's manifest declares no `[replay]` command.
    NoCommand,
    /// The plugin's program is not one quantick starts, and why.
    Refused(String),
    /// The provider is switched off; carries its name.
    TurnedOff(String),
    /// The provider's feed does not take the symbol; carries what it takes.
    Symbol(String),
}

impl DownloadError {
    /// What to change so a download can start.
    #[must_use]
    pub fn advice(&self) -> String {
        match self {
            DownloadError::ScriptMissing { looked_for } => format!(
                "quantick could not find {looked_for}. Run the app from the \
                 repository, or copy the tools folder next to the executable."
            ),
            DownloadError::NoInterpreter { tried } => format!(
                "No interpreter was found (tried {tried}). Install it and \
                 make sure it is on PATH."
            ),
            DownloadError::NoCommand => "Pick a provider that can download days.".to_string(),
            DownloadError::Refused(_) => "Install the plugin again.".to_string(),
            DownloadError::TurnedOff(_) => "Turn it on in the plugin list.".to_string(),
            DownloadError::Symbol(_) => "Ask the source that lists this symbol.".to_string(),
        }
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::ScriptMissing { looked_for } => {
                write!(f, "the exporter {looked_for} was not found")
            }
            DownloadError::NoInterpreter { .. } => write!(f, "no interpreter was found"),
            DownloadError::NoCommand => write!(f, "this provider has no download"),
            DownloadError::Refused(why) => f.write_str(why),
            DownloadError::TurnedOff(name) => write!(f, "{name} is turned off"),
            DownloadError::Symbol(takes) => write!(f, "this source takes {takes}"),
        }
    }
}

/// A provider that can list and download replay sessions: what command answers
/// a request. Running it, reading it and cancelling it live in [`run`].
pub trait SessionSource: Send + Sync {
    /// Name for the interface.
    fn label(&self) -> String;

    /// The commands that could answer `request`, best first: on Windows
    /// `python` is often a Store stub and the real interpreter is `py`.
    ///
    /// # Errors
    ///
    /// [`DownloadError`] when the command cannot be invoked at all.
    fn commands(&self, request: &DownloadRequest) -> Result<Vec<Command>, DownloadError>;
}

/// What downloads a provider's days, looked up as each request starts: a
/// plugin turned off or replaced since the last one answers as it stands now.
pub type Lookup = Box<dyn Fn(&str) -> Result<Box<dyn SessionSource>, DownloadError>>;

/// The `[replay]` command of a provider's manifest.
pub struct ManifestSource {
    manifest: PluginManifest,
    /// An installed plugin's folder and declared hash; `None` for a provider
    /// built into quantick.
    plugin: Option<(PathBuf, Option<String>)>,
    /// Where to look for the command's script.
    roots: Vec<PathBuf>,
    /// Handed to the command as [`DATA_DIR_ENV`].
    data_dir: Option<PathBuf>,
}

impl ManifestSource {
    /// `data_dir` is the user's own folder, where the live bridge leaves what
    /// it measured; `None` where the platform has none.
    #[must_use]
    pub fn new(manifest: &PluginManifest, data_dir: Option<&Path>) -> Self {
        Self {
            manifest: manifest.clone(),
            plugin: None,
            roots: mt5_bridge::default_search_roots(),
            data_dir: data_dir.map(Path::to_path_buf),
        }
    }

    /// An installed plugin in `folder`, its program started as the live one is.
    #[must_use]
    pub fn installed(manifest: PluginManifest, folder: PathBuf, hash: Option<String>) -> Self {
        Self {
            manifest,
            plugin: Some((folder, hash)),
            roots: Vec::new(),
            data_dir: None,
        }
    }

    /// The arguments after the command's own, in order.
    #[must_use]
    pub fn arguments(request: &DownloadRequest) -> Vec<String> {
        let mut args = vec![
            "--symbol".to_string(),
            request.symbol.clone(),
            "--out".to_string(),
            request.out_dir.display().to_string(),
        ];
        for (key, value) in &request.answers {
            args.push(format!("--{key}"));
            args.push(value.clone());
        }
        match &request.day {
            Some(day) => {
                args.push("--day".to_string());
                args.push(day.clone());
                args.push("--context-sessions".to_string());
                args.push(request.context_sessions.to_string());
            }
            None => args.push("--probe".to_string()),
        }
        args
    }
}

impl SessionSource for ManifestSource {
    fn label(&self) -> String {
        self.manifest.name.clone()
    }

    fn commands(&self, request: &DownloadRequest) -> Result<Vec<Command>, DownloadError> {
        let declared = self.manifest.replay.as_ref();
        let Some((program, rest)) = declared.and_then(|replay| replay.command.split_first()) else {
            return Err(DownloadError::NoCommand);
        };
        if let (Some((folder, hash)), Some(replay)) = (&self.plugin, declared) {
            let (id, argv) = (&self.manifest.id, &replay.command);
            let mut command = quantick_plugin_host::tool_command(id, argv, folder, hash.as_deref())
                .map_err(|error| DownloadError::Refused(error.to_string()))?;
            // It runs in its own folder, where a relative path names another.
            let mut request = request.clone();
            request.out_dir = std::path::absolute(&request.out_dir).unwrap_or(request.out_dir);
            command.args(Self::arguments(&request));
            return Ok(vec![command]);
        }
        let mut args = rest.to_vec();
        if let Some(script) = args.first_mut() {
            let found = mt5_bridge::resolve_script(script, &self.roots).ok_or_else(|| {
                DownloadError::ScriptMissing {
                    looked_for: script.clone(),
                }
            })?;
            *script = found.display().to_string();
        }
        args.extend(Self::arguments(request));
        Ok(mt5_bridge::interpreter_candidates(program)
            .into_iter()
            .map(|program| {
                let mut command = Command::new(program);
                command.args(&args);
                match &self.data_dir {
                    Some(dir) => command.env(DATA_DIR_ENV, dir),
                    None => command.env_remove(DATA_DIR_ENV),
                };
                command
            })
            .collect())
    }
}

/// A download in flight. Dropping it stops its command, after [`EXIT_GRACE`].
pub struct DownloadJob {
    /// Answers as they arrive; the sender is dropped when the job ends.
    pub events: Receiver<ReplayAnswer>,
    cancelled: Arc<AtomicBool>,
}

impl DownloadJob {
    /// A job whose worker is already gone: the receiver end alone, with
    /// nothing behind it.
    ///
    /// What a killed terminal and a crashed exporter look like
    /// to the panel draining it — a channel that only ever says
    /// `Disconnected`. Lets the paths that have to survive that be tested
    /// without a process, which is the only way they are exercised at all.
    ///
    /// Test support, published on purpose rather than `#[cfg(test)]`, for the
    /// reason [`crate::replay::test_support`] spells out in full: the attribute
    /// is false when this crate is compiled as a dependency, and the panel that
    /// needs this constructor is in `app`, one crate up.
    #[must_use]
    pub fn stopped_for_test(events: Receiver<ReplayAnswer>) -> Self {
        Self {
            events,
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl DownloadJob {
    /// Ask the download to stop.
    ///
    /// The process is killed at once, silent or not. The exporter writes each
    /// file beside its destination and moves it into place only once whole, so a cancelled download leaves nothing the
    /// session browser would list as a playable day.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Whether [`Self::cancel`] was asked.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// Start `request` on `source`, reporting progress on a channel.
///
/// Runs on its own thread: an export of a busy session day moves tens of
/// millions of ticks, and none of that may happen on the thread drawing the
/// chart.
///
/// # Errors
///
/// [`DownloadError`] when the source cannot be invoked at all.
pub fn run(
    source: &dyn SessionSource,
    request: &DownloadRequest,
) -> Result<DownloadJob, DownloadError> {
    let commands = source.commands(request)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let label = source.label();
    let out_dir = request.out_dir.clone();

    std::thread::Builder::new()
        .name("quantick-replay-download".into())
        .spawn(move || pump(commands, &label, &out_dir, &tx, &flag))
        .invariant("spawn replay download thread");

    Ok(DownloadJob {
        events: rx,
        cancelled,
    })
}

/// How many of the exporter's last lines an unexplained exit carries.
///
/// Enough for a Python traceback's business end — the raise and the line that
/// raised it — and short enough to stay inside the panel without turning the
/// interface into a log viewer.
const FAILURE_TAIL_LINES: usize = 4;

/// What the exporter said just before it stopped, as advice a person can read.
///
/// `None` when it said nothing: an empty box under a headline would be one
/// more thing to interpret, and silence is already reported by the headline.
fn last_words<'a>(tail: impl Iterator<Item = &'a str>) -> Option<String> {
    let body: Vec<String> = tail.map(short).collect();
    if body.is_empty() {
        return None;
    }
    Some(format!("It last said:\n{}", body.join("\n")))
}

/// The most of one line logged or shown.
const SHOWN_CHARS: usize = 300;

fn short(line: &str) -> String {
    line.chars().take(SHOWN_CHARS).collect()
}

/// Nothing outside the folder asked for is ever opened: a landed day is a
/// file under `out_dir`, links followed, or the download failed.
fn trusted(answer: ReplayAnswer, label: &str, out_dir: &Path) -> ReplayAnswer {
    let ReplayAnswer::Done { tape } = &answer else {
        return answer;
    };
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let mut both = real(tape).zip(real(out_dir)).into_iter();
    if both.any(|(tape, out_dir)| tape.starts_with(out_dir) && tape.is_file()) {
        return answer;
    }
    ReplayAnswer::Failed {
        headline: format!("{label} named no file of the replay folder"),
        fix: None,
        every_day: true,
        ask: None,
    }
}

/// How long a cancel may wait on a command that says nothing.
const CANCEL_POLL: Duration = Duration::from_millis(50);

/// How long a command may take to leave once it has answered or its job is
/// dropped: time to delete what it no longer needs.
const EXIT_GRACE: Duration = Duration::from_secs(5);

/// Whether the command is to be killed now: at once on a cancel, else when
/// `due` passes. A dropped job, which held the flag's other half, sets it.
fn must_stop(cancelled: &Arc<AtomicBool>, due: &mut Option<Instant>) -> bool {
    if Arc::strong_count(cancelled) == 1 {
        due.get_or_insert_with(|| Instant::now() + EXIT_GRACE);
    }
    cancelled.load(Ordering::Relaxed) || due.is_some_and(|due| Instant::now() >= due)
}

/// Wait for the command to exit, still ready to kill it.
fn leave(
    child: &mut Child,
    cancelled: &Arc<AtomicBool>,
    mut due: Option<Instant>,
) -> std::io::Result<ExitStatus> {
    loop {
        if must_stop(cancelled, &mut due) {
            let _ = child.kill();
            return child.wait();
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(CANCEL_POLL);
    }
}

/// The lines of `stderr`, read on their own thread: a read that blocks must not
/// keep a cancel waiting.
fn lines_of(stderr: ChildStderr) -> Receiver<String> {
    let (tx, rx) = std::sync::mpsc::sync_channel(64);
    std::thread::Builder::new()
        .name("quantick-replay-stderr".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            loop {
                line.clear();
                // A longer line comes in pieces, none of which is an answer.
                let mut capped = (&mut reader).take(MAX_LINE_BYTES as u64);
                if !matches!(capped.read_until(b'\n', &mut line), Ok(1..)) {
                    break;
                }
                let text = String::from_utf8_lossy(&line);
                if tx.send(text.trim_end().to_owned()).is_err() {
                    break;
                }
            }
        })
        .invariant("spawn replay stderr thread");
    rx
}

/// Run the command and translate its stderr until it ends or is cancelled.
fn pump(
    mut commands: Vec<Command>,
    label: &str,
    out_dir: &Path,
    tx: &Sender<ReplayAnswer>,
    cancelled: &Arc<AtomicBool>,
) {
    // Try each candidate interpreter in turn: on Windows `python` is often a
    // Store stub, and the working one answers to `py`.
    let mut last_error = None;
    let mut spawned = None;
    for command in &mut commands {
        command.stdout(Stdio::null()).stderr(Stdio::piped());
        quantick_plugin_host::hide_console(command);
        match command.spawn() {
            Ok(child) => {
                spawned = Some(child);
                break;
            }
            Err(e) => last_error = Some(e),
        }
    }
    let Some(mut child) = spawned else {
        let detail =
            last_error.map_or_else(|| "no interpreter to try".to_string(), |e| e.to_string());
        let program = commands.first().map(|command| command.get_program());
        let _ = tx.send(ReplayAnswer::Failed {
            headline: format!("{label} could not be started: {detail}"),
            fix: program.map(|program| {
                let program = program.to_string_lossy();
                format!("Install {program} and make sure it is on PATH.")
            }),
            every_day: true,
            ask: None,
        });
        return;
    };
    let Some(stderr) = child.stderr.take() else {
        return;
    };

    // The last thing the exporter said before it stopped, kept for the exit
    // that explains nothing. A `NameError` on the line before the file is
    // written exits 1 with a perfectly clear Python traceback on stderr, and
    // the interface used to show none of it — "MetaTrader 5 stopped with code
    // 1" is what a whole afternoon of that bug looked like from the outside.
    let mut tail: VecDeque<String> = VecDeque::with_capacity(FAILURE_TAIL_LINES);
    // Whether the exporter's answer already reached the interface. A refusal is
    // a plain sentence with a fix attached; the exit code that follows an
    // answer explains nothing and must not overwrite it.
    let mut explained = false;
    let mut due = None;
    let lines = lines_of(stderr);
    loop {
        if must_stop(cancelled, &mut due) {
            let _ = child.kill();
            break;
        }
        let line = match lines.recv_timeout(CANCEL_POLL) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // Verbatim to the log, recognised or not: a diagnostic this build does
        // not know about is still the thing a person needs when it goes wrong.
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "REPLAY_DOWNLOAD_LINE",
            source = label,
            line = short(&line).as_str(),
            "exporter said"
        );
        let answer = serde_json::from_str::<ReplayAnswer>(line.trim()).ok();
        match answer.map(|answer| trusted(answer.checked(), label, out_dir)) {
            Some(event) => {
                if matches!(
                    event,
                    ReplayAnswer::Days { .. }
                        | ReplayAnswer::Done { .. }
                        | ReplayAnswer::Failed { .. }
                ) {
                    explained = true;
                    due.get_or_insert_with(|| Instant::now() + EXIT_GRACE);
                }
                // A job that is gone is seen by `must_stop`.
                let _ = tx.send(event);
            }
            // Only what the app could *not* read is worth quoting back: a
            // recognised line already reached the panel as plain words, and
            // showing its JSON underneath would be the event code the
            // interface deliberately never puts in front of a person.
            None if !line.trim().is_empty() => {
                if tail.len() == FAILURE_TAIL_LINES {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
            None => {}
        }
    }

    // Closing stderr is not leaving.
    match leave(&mut child, cancelled, due) {
        Ok(status) if status.success() => {}
        // Already answered, in the exporter's own words. The exit code adds
        // nothing a person can act on.
        Ok(_) if explained => {}
        Ok(status) if cancelled.load(Ordering::Relaxed) => {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_DOWNLOAD_CANCELLED",
                code = status.code().unwrap_or(-1),
                "download cancelled by the user"
            );
        }
        Ok(status) => {
            // A non-zero exit with no `Failed` line already sent would leave
            // the interface waiting forever, so the exit itself becomes one —
            // carrying what the exporter last said, because an exit code alone
            // is a fact about the process, not about the download.
            let _ = tx.send(ReplayAnswer::Failed {
                headline: format!("{label} stopped with code {}", status.code().unwrap_or(-1)),
                fix: last_words(tail.iter().map(String::as_str)),
                every_day: false,
                ask: None,
            });
        }
        Err(e) => {
            let _ = tx.send(ReplayAnswer::Failed {
                headline: format!("{label} could not be waited on: {e}"),
                fix: None,
                every_day: false,
                ask: None,
            });
        }
    }
}

#[cfg(test)]
#[path = "replay_download_tests.rs"]
mod replay_download_tests;
