//! What a run leaves on disk about itself: its log, a crash report when it
//! panics, and a marker that outlives it when it ends any other way.
//!
//! One folder holds them all, each named by the run's [`stamp`]. The marker is
//! held locked for as long as the process lives and the system lets go of the
//! lock however the process ends, so an unlocked marker is a run that never
//! reached [`RunFiles::finish`], and a second copy still running is never
//! taken for one.
//!
//! A log that reaches its size cap goes on in a new part (`<stamp>.2.log`),
//! and only the run's newest parts are kept, so a copy left open for days
//! cannot fill the disk.
//!
//! Nothing here can stop the app: a file that cannot be opened or written is
//! done without. [`crate::log_sink`] owns the thread that writes the log.

use quantick_engine::civil::civil_utc;
use std::backtrace::Backtrace;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// Runs whose log is kept, this one among them, and crash reports kept.
const KEPT: usize = 10;
/// Panics one run reports: a worker that panics on every job must not fill
/// the disk.
const MAX_REPORTS: usize = 8;
/// The size a log part may reach before the next line starts a new one.
pub(crate) const MAX_PART_BYTES: u64 = 50 * 1024 * 1024;
/// Parts one run keeps, the one being written among them.
const KEPT_PARTS: u32 = 3;

/// A file's name around the stamp.
type Shape = (&'static str, &'static str);
const LOG: Shape = ("quantick-", ".log");
const CRASH: Shape = ("crash-", ".txt");
const MARKER: Shape = ("running-", ".marker");
/// A marker not locked yet, which no other start reads.
const UNLOCKED_MARKER: Shape = ("running-", ".new");

/// This run's files in the log folder.
pub(crate) struct RunFiles {
    folder: PathBuf,
    stamp: String,
    /// The commit the binary was built from, when its build said so.
    commit: Option<&'static str>,
    /// The locked marker, when the folder's file system can lock one.
    marker: Option<File>,
    reports: AtomicUsize,
    /// The log part being written, which [`RunLog`] moves on.
    part: Arc<AtomicU32>,
}

/// This run's log, in parts of a limited size.
pub(crate) struct RunLog {
    folder: PathBuf,
    stamp: String,
    file: File,
    part: Arc<AtomicU32>,
    max_part_bytes: u64,
    /// Bytes written to the open part.
    written: u64,
}

/// The name of a run started at `started_ms`: names sort by start time, and
/// the process id keeps two copies apart.
pub(crate) fn stamp(started_ms: i64, process_id: u32) -> String {
    format!("{}-{process_id}", utc(started_ms))
}

/// `20261226T143005.123Z`.
fn utc(at_ms: i64) -> String {
    let (year, month, day, hour, minute, second) = civil_utc(at_ms);
    let ms = at_ms.rem_euclid(1_000);
    format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}.{ms:03}Z")
}

impl RunFiles {
    /// Open this run's log in `folder`, saying first which earlier runs ended
    /// without a clean exit, and delete the oldest files. `None` when the log
    /// cannot be opened: the run then leaves nothing on disk. A log part
    /// holds up to `max_part_bytes`.
    pub(crate) fn open(
        folder: &Path,
        stamp: String,
        commit: Option<&'static str>,
        max_part_bytes: u64,
    ) -> Option<(Self, RunLog)> {
        fs::create_dir_all(folder).ok()?;
        let part = Arc::new(AtomicU32::new(1));
        let mut log = RunLog {
            folder: folder.to_owned(),
            stamp: stamp.clone(),
            file: open_part(folder, &stamp, 1)?,
            part: Arc::clone(&part),
            max_part_bytes,
            written: 0,
        };
        let (unclean, mut running) = settle_markers(folder);
        let logs = logs(folder);
        for earlier in unclean {
            let last = logs.get(&earlier).and_then(BTreeSet::last);
            let name = log_name(&earlier, last.copied().unwrap_or(1));
            log.write_line(
                format!("quantick: the run logged in {name} ended without a clean exit\n")
                    .as_bytes(),
            );
        }
        running.push(stamp.clone());
        prune(folder, &running);
        let marker = hold_marker(folder, &stamp);
        let run = Self {
            folder: folder.to_owned(),
            stamp,
            commit,
            marker,
            reports: AtomicUsize::new(0),
            part,
        };
        Some((run, log))
    }

    /// The process is ending as it should: nothing to report next time.
    pub(crate) fn finish(&self) {
        if self.marker.is_some() {
            let _ = fs::remove_file(path(&self.folder, MARKER, &self.stamp));
        }
    }

    /// Write what a panic hook was told, at `at_ms`. The panic is on disk
    /// before the backtrace is resolved, which is slow and can itself fail.
    /// Must not panic: that would abort the process.
    pub(crate) fn record_panic(&self, info: &PanicHookInfo<'_>, at_ms: i64) {
        if self.reports.fetch_add(1, Ordering::Relaxed) >= MAX_REPORTS {
            return;
        }
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed");
        let message = info
            .payload_as_str()
            .unwrap_or("(a payload that is not text)");
        let location = info
            .location()
            .map_or_else(|| "unknown".to_owned(), ToString::to_string);
        let crash = path(&self.folder, CRASH, &self.stamp);
        append(
            &crash,
            &format!(
                "quantick {} (commit {})\ntime: {}\nthread: {thread}\nlocation: {location}\nmessage: {message}\n",
                env!("CARGO_PKG_VERSION"),
                self.commit.unwrap_or("unknown"),
                utc(at_ms),
            ),
        );
        self.append_to_log(&format!(
            "quantick: thread '{thread}' panicked at {location}: {message}; see {}\n",
            name(CRASH, &self.stamp)
        ));
        // A build without symbols prints bare addresses; the hook's own places
        // them in the binary, which loads somewhere else on every run.
        append(
            &crash,
            &format!(
                "stamp function at: {:p}\nbacktrace:\n{:#}\n",
                stamp as *const (),
                Backtrace::force_capture()
            ),
        );
    }

    /// Put `text` in the log file alone, as said at `at_ms`.
    pub(crate) fn note(&self, text: &str, at_ms: i64) {
        self.append_to_log(&format!("{} quantick: {text}\n", utc(at_ms)));
    }

    /// Append `text` to the log part being written, past the writer thread.
    fn append_to_log(&self, text: &str) {
        let log = log_name(&self.stamp, self.part.load(Ordering::Acquire));
        append(&self.folder.join(log), text);
    }
}

impl RunLog {
    /// Append `line`, in a new part when it would take the open one past its
    /// size. A file that fails loses the line and nothing else.
    pub(crate) fn write_line(&mut self, line: &[u8]) {
        let bytes = line.len() as u64;
        if self.written > 0 && self.written.saturating_add(bytes) > self.max_part_bytes {
            self.next_part();
        }
        // A lost line fills nothing: on a full disk it must not bring on the
        // new part that deletes an old one.
        if self.file.write_all(line).is_ok() {
            self.written = self.written.saturating_add(bytes);
        }
    }

    /// Open the next part and delete those too old to keep. When it cannot be
    /// opened the log goes on in this one, and tries again a part's size on.
    fn next_part(&mut self) {
        self.written = 0;
        let part = self.part.load(Ordering::Acquire).saturating_add(1);
        let Some(file) = open_part(&self.folder, &self.stamp, part) else {
            return;
        };
        self.file = file;
        self.part.store(part, Ordering::Release);
        // Every older one: a part another program held open is tried again.
        for old in 1..=part.saturating_sub(KEPT_PARTS) {
            let _ = fs::remove_file(self.folder.join(log_name(&self.stamp, old)));
        }
    }
}

fn open_part(folder: &Path, stamp: &str, part: u32) -> Option<File> {
    OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(folder.join(log_name(stamp, part)))
        .ok()
}

/// The name of one part of a run's log; the first carries no number.
fn log_name(stamp: &str, part: u32) -> String {
    if part <= 1 {
        name(LOG, stamp)
    } else {
        name(LOG, &format!("{stamp}.{part}"))
    }
}

fn name((prefix, suffix): Shape, stamp: &str) -> String {
    format!("{prefix}{stamp}{suffix}")
}

fn path(folder: &Path, shape: Shape, stamp: &str) -> PathBuf {
    folder.join(name(shape, stamp))
}

fn append(path: &Path, text: &str) {
    if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(path) {
        let _ = file.write_all(text.as_bytes());
    }
}

/// The stamps of the `shape` files in `folder`, oldest first. Any other file
/// there is not ours to touch.
fn stamps(folder: &Path, shape: Shape) -> Vec<String> {
    let mut found = stems(folder, shape);
    found.retain(|stem| is_stamp(stem));
    found.sort_unstable();
    found
}

/// The runs with a log in `folder`, oldest first, and the parts of each.
fn logs(folder: &Path) -> BTreeMap<String, BTreeSet<u32>> {
    let mut runs: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for stem in stems(folder, LOG) {
        let (stamp, part) = match stem.rsplit_once('.') {
            Some((stamp, part)) if is_stamp(stamp) => (stamp, part.parse().ok()),
            _ => (stem.as_str(), is_stamp(&stem).then_some(1)),
        };
        if let Some(part) = part {
            runs.entry(stamp.to_owned()).or_default().insert(part);
        }
    }
    runs
}

/// What stands between prefix and suffix in the names of the `shape` files.
fn stems(folder: &Path, (prefix, suffix): Shape) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let stem = name.to_str()?.strip_prefix(prefix)?.strip_suffix(suffix)?;
            Some(stem.to_owned())
        })
        .collect()
}

/// Whether `text` has the shape [`stamp`] writes.
fn is_stamp(text: &str) -> bool {
    text.split_once("Z-").is_some_and(|(time, process_id)| {
        time.len() == "20261226T143005.123".len()
            && time
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'T' | b'.'))
            && !process_id.is_empty()
            && process_id.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The runs that ended without removing their marker, which is removed here
/// so each is told once, and the runs still going. A marker that cannot be
/// read or locked for any reason counts as still going.
fn settle_markers(folder: &Path) -> (Vec<String>, Vec<String>) {
    stamps(folder, MARKER).into_iter().partition(|stamp| {
        let marker = path(folder, MARKER, stamp);
        File::open(&marker).is_ok_and(|file| file.try_lock().is_ok())
            && fs::remove_file(&marker).is_ok()
    })
}

/// Create this run's marker, locked before it takes the name another start
/// reads. No marker where the file system cannot lock: an unlocked one would
/// read as a crash.
fn hold_marker(folder: &Path, stamp: &str) -> Option<File> {
    let unlocked = path(folder, UNLOCKED_MARKER, stamp);
    let file = File::create_new(&unlocked).ok()?;
    if file.try_lock().is_ok() && fs::rename(&unlocked, path(folder, MARKER, stamp)).is_ok() {
        return Some(file);
    }
    let _ = fs::remove_file(&unlocked);
    None
}

/// Delete the logs, every part, and the crash reports of all but the newest
/// [`KEPT`] runs that have one, sparing the runs still `running`.
fn prune(folder: &Path, running: &[String]) {
    let logs = logs(folder);
    for stamp in surplus(logs.keys().cloned().collect(), running) {
        for part in &logs[&stamp] {
            let _ = fs::remove_file(folder.join(log_name(&stamp, *part)));
        }
    }
    for stamp in surplus(stamps(folder, CRASH), running) {
        let _ = fs::remove_file(path(folder, CRASH, &stamp));
    }
}

/// The runs of `found`, oldest first, that go.
fn surplus(mut found: Vec<String>, running: &[String]) -> Vec<String> {
    found.truncate(found.len().saturating_sub(KEPT));
    found.retain(|stamp| !running.contains(stamp));
    found
}

#[cfg(test)]
#[path = "run_files_tests.rs"]
mod run_files_tests;
