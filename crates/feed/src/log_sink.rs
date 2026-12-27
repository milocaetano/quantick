//! Where log lines leave the process: off the frame, through one writer
//! thread.
//!
//! Every `tracing` event used to write straight to stderr on the thread that
//! raised it — the UI thread included, several lines at a time when the
//! health summary falls due. A slow sink (a file on a disk a build is
//! hammering, a console window being drawn) then held the frame: the trader's
//! freeze dumps show the UI thread inside `NtWriteFile` under
//! `HealthReading::warn_breaches` (`quantick_chart::health_summary`) and
//! `worker_diagnostics::emit_if_due`.
//!
//! Now a line is formatted where it is raised and queued; the writer thread
//! does the I/O. The queue is bounded, so a sink that never drains costs
//! memory once and nothing after: a line that finds it full is dropped and
//! counted, and the count rides in front of the next line that gets in, so
//! the notice sits exactly where the gap is. A gap is announced, never
//! silent — at exit and on a panic too, which drain the queue first.
//!
//! The same thread writes each line to this run's log file, when there is one
//! (`run_files`), and a panic is reported there too, as is a frame that does
//! not end ([`crate::frame_hang`]).
//!
//! It lives here because this is the level of the graph that owns threads;
//! the app hands `tracing` a closure over [`LogSink::line`].

use crate::clock::wall_clock_ms;
use crate::frame_hang::Watchdog;
use crate::run_files::{MAX_PART_BYTES, RunFiles, RunLog, stamp};
use quantick_engine::invariant::Invariant;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

/// Lines the queue holds before new ones are dropped: minutes of the busiest
/// log this app writes, a few megabytes at worst.
pub const LOG_QUEUE_LINES: usize = 8_192;
/// How long an exit or a panic waits for queued lines to reach the sink.
const DRAIN_BUDGET: Duration = Duration::from_secs(2);

/// The process's sink, installed once by [`install`].
static SINK: OnceLock<LogSink> = OnceLock::new();
/// This run's files, when [`install`] could open them.
static RUN: OnceLock<RunFiles> = OnceLock::new();
/// What watches the frames of a run with files, until the exit stops it.
static WATCHDOG: Mutex<Option<Watchdog>> = Mutex::new(None);

/// A handle onto the writer thread's queue; cheap to clone.
#[derive(Clone)]
pub struct LogSink {
    queue: SyncSender<Vec<u8>>,
    counts: Arc<Counts>,
}

struct Counts {
    capacity: usize,
    /// Lines queued and not yet written.
    pending: AtomicUsize,
    /// Lines dropped and not yet announced.
    dropped: AtomicU64,
}

/// One event's bytes, queued whole when the formatter lets go of it.
pub struct LogLine {
    sink: LogSink,
    bytes: Vec<u8>,
}

impl LogSink {
    /// A sink whose writer thread writes to `out`, in order.
    pub fn spawn(out: impl Write + Send + 'static, capacity: usize) -> Self {
        let capacity = capacity.max(1);
        let (queue, lines) = sync_channel(capacity);
        let counts = Arc::new(Counts {
            capacity,
            pending: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
        });
        let writer_counts = Arc::clone(&counts);
        std::thread::Builder::new()
            .name("quantick-log".into())
            .spawn(move || write_lines(out, &lines, &writer_counts))
            .invariant("the log writer thread starts");
        Self { queue, counts }
    }

    /// A writer for one event: its bytes are queued when it is dropped.
    #[must_use]
    pub fn line(&self) -> LogLine {
        LogLine {
            sink: self.clone(),
            bytes: Vec::new(),
        }
    }

    /// Queue `bytes` without waiting, behind the notice of any gap before
    /// it. A full queue drops it, and the gap carries on to the next line.
    fn send(&self, bytes: Vec<u8>) {
        let gap = self.counts.dropped.swap(0, Ordering::AcqRel);
        let bytes = if gap == 0 {
            bytes
        } else {
            let mut announced = self.notice(gap);
            announced.extend_from_slice(&bytes);
            announced
        };
        self.counts.pending.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = self.queue.try_send(bytes) {
            self.counts.pending.fetch_sub(1, Ordering::AcqRel);
            if let TrySendError::Full(_) = error {
                self.counts.dropped.fetch_add(gap + 1, Ordering::AcqRel);
            }
        }
    }

    fn notice(&self, gap: u64) -> Vec<u8> {
        format!(
            "quantick: {gap} log line(s) dropped: the log sink fell {} lines behind\n",
            self.counts.capacity
        )
        .into_bytes()
    }

    /// Wait up to `budget` for every queued line to be written, announcing
    /// a gap that no later line will carry.
    pub fn drain(&self, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        loop {
            if self.counts.pending.load(Ordering::Acquire) == 0 {
                let gap = self.counts.dropped.swap(0, Ordering::AcqRel);
                if gap == 0 {
                    return true;
                }
                self.send_notice(gap);
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn send_notice(&self, gap: u64) {
        self.counts.pending.fetch_add(1, Ordering::AcqRel);
        if self.queue.try_send(self.notice(gap)).is_err() {
            self.counts.pending.fetch_sub(1, Ordering::AcqRel);
            self.counts.dropped.fetch_add(gap, Ordering::AcqRel);
        }
    }
}

impl Write for LogLine {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for LogLine {
    fn drop(&mut self) {
        if !self.bytes.is_empty() {
            self.sink.send(std::mem::take(&mut self.bytes));
        }
    }
}

/// The writer thread: each line in order. A write that fails loses that
/// line and no other — the next one is tried as if nothing happened.
fn write_lines(mut out: impl Write, lines: &Receiver<Vec<u8>>, counts: &Counts) {
    for line in lines {
        let _ = out.write_all(&line);
        let _ = out.flush();
        counts.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The process's two outputs. The file comes first, so a console that stops
/// reading does not cost it the line; a file that fails is passed over.
struct FileAndStderr {
    file: Option<RunLog>,
}

impl Write for FileAndStderr {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(file) = &mut self.file {
            file.write_line(&without_colours(buf));
        }
        std::io::stderr().write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stderr().flush()
    }
}

/// `line` without the terminal codes (`ESC [`, parameters, one final byte)
/// that colour it on a console. A code cut short takes no text with it.
fn without_colours(line: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.iter().position(|byte| *byte == 0x1b) {
        plain.extend_from_slice(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(code) = rest.strip_prefix(b"[") {
            let parameters = code
                .iter()
                .take_while(|byte| (0x20..=0x3f).contains(*byte))
                .count();
            rest = match code[parameters..].split_first() {
                Some((0x40..=0x7e, after)) => after,
                _ => &code[parameters..],
            };
        }
    }
    plain.extend_from_slice(rest);
    plain
}

/// Install the process sink onto stderr and this run's log in `logs`, once,
/// and hand back its handle. A panic drains it before the panic message, so
/// the lines that led up to the panic come out ahead of it, then writes the
/// crash report.
fn install(logs: Option<PathBuf>, commit: Option<&'static str>) -> LogSink {
    SINK.get_or_init(|| {
        let file = logs.and_then(|folder| {
            let stamp = stamp(wall_clock_ms(), std::process::id());
            let (run, file) = RunFiles::open(&folder, stamp, commit, MAX_PART_BYTES)?;
            let _ = RUN.set(run);
            Some(file)
        });
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            drain();
            if let Some(run) = RUN.get() {
                run.record_panic(info, wall_clock_ms());
            }
            previous(info);
        }));
        LogSink::spawn(FileAndStderr { file }, LOG_QUEUE_LINES)
    })
    .clone()
}

/// Install the process's `tracing` subscriber over the process's sink: one
/// writer thread carries every event to stderr and to a file of this run's in
/// `logs`, never the thread that raised it. A crash report names `commit`, the
/// one the binary was built from. The level is `RUST_LOG` (default
/// `quantick=info`); `json` writes newline-delimited JSON that an operator or
/// an AI diagnostic tool can parse without scraping prose. Deterministic cores
/// emit nothing, so logging can never affect replay results. Called on the
/// window's thread, whose frames are watched from here on. Once per process: a
/// second call panics, as any second global subscriber does.
pub fn install_subscriber(json: bool, logs: Option<PathBuf>, commit: Option<&'static str>) {
    use tracing_subscriber::EnvFilter;
    let sink = install(logs, commit);
    watch_frames();
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("quantick=info"));
    let fmt = tracing_subscriber::fmt()
        .with_writer(move || sink.line())
        .with_env_filter(filter)
        .with_target(true);
    if json {
        fmt.json()
            .flatten_event(true)
            .with_current_span(true)
            .with_span_list(true)
            .init();
    } else {
        fmt.init();
    }
}

/// Record a frame of this thread's that does not end, in this run's log file
/// and nowhere else; without one there is nothing to watch for.
fn watch_frames() {
    let Some(run) = RUN.get() else {
        return;
    };
    let thread = std::thread::current();
    let name = thread.name().unwrap_or("unnamed").to_owned();
    let watchdog = Watchdog::spawn(name, move |text| run.note(text, wall_clock_ms()));
    if let Ok(mut held) = WATCHDOG.lock() {
        *held = watchdog;
    }
}

/// Before the process ends as it should: stop watching the frames, let what
/// was logged reach the sink, and record the clean exit.
pub fn drain_before_exit() {
    let watchdog = WATCHDOG.lock().ok().and_then(|mut held| held.take());
    if let Some(watchdog) = watchdog {
        watchdog.stop();
    }
    drain();
    if let Some(run) = RUN.get() {
        run.finish();
    }
}

/// Let what was logged reach the sink.
fn drain() {
    if let Some(sink) = SINK.get() {
        let _ = sink.drain(DRAIN_BUDGET);
    }
}

#[cfg(test)]
#[path = "log_sink_tests.rs"]
mod log_sink_tests;
