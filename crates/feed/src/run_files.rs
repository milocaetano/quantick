//! What a run leaves on disk about itself: its log, a crash report when it
//! panics, and a marker that outlives it when it ends any other way.
//!
//! One folder holds them all, each named by the run's [`stamp`]. The marker is
//! held locked for as long as the process lives and the system lets go of the
//! lock however the process ends, so an unlocked marker is a run that never
//! reached [`RunFiles::finish`], and a second copy still running is never
//! taken for one.
//!
//! Nothing here can stop the app: a file that cannot be opened or written is
//! done without. [`crate::log_sink`] owns the thread that writes the log.

use quantick_engine::civil::civil_utc;
use std::backtrace::Backtrace;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Logs kept, this run's among them, and crash reports kept.
const KEPT: usize = 10;
/// Panics one run reports: a worker that panics on every job must not fill
/// the disk.
const MAX_REPORTS: usize = 8;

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
    /// cannot be opened: the run then leaves nothing on disk.
    pub(crate) fn open(
        folder: &Path,
        stamp: String,
        commit: Option<&'static str>,
    ) -> Option<(Self, File)> {
        fs::create_dir_all(folder).ok()?;
        let mut log = OpenOptions::new()
            .append(true)
            .create_new(true)
            .open(path(folder, LOG, &stamp))
            .ok()?;
        let (unclean, mut running) = settle_markers(folder);
        for earlier in unclean {
            let name = name(LOG, &earlier);
            let _ = log.write_all(
                format!("quantick: the run logged in {name} ended without a clean exit\n")
                    .as_bytes(),
            );
        }
        running.push(stamp.clone());
        prune(folder, LOG, &running);
        prune(folder, CRASH, &running);
        let marker = hold_marker(folder, &stamp);
        let run = Self {
            folder: folder.to_owned(),
            stamp,
            commit,
            marker,
            reports: AtomicUsize::new(0),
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
        append(
            &path(&self.folder, LOG, &self.stamp),
            &format!(
                "quantick: thread '{thread}' panicked at {location}: {message}; see {}\n",
                name(CRASH, &self.stamp)
            ),
        );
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
fn stamps(folder: &Path, (prefix, suffix): Shape) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let stamp = name.to_str()?.strip_prefix(prefix)?.strip_suffix(suffix)?;
            is_stamp(stamp).then(|| stamp.to_owned())
        })
        .collect();
    found.sort_unstable();
    found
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

/// Delete all but the newest [`KEPT`] of the `shape` files, sparing those of
/// the runs still `running`.
fn prune(folder: &Path, shape: Shape, running: &[String]) {
    let found = stamps(folder, shape);
    let surplus = found.len().saturating_sub(KEPT);
    for stamp in found.iter().take(surplus) {
        if !running.contains(stamp) {
            let _ = fs::remove_file(path(folder, shape, stamp));
        }
    }
}

#[cfg(test)]
#[path = "run_files_tests.rs"]
mod run_files_tests;
