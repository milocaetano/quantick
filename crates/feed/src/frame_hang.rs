//! A frame that never ends, recorded while it holds the window.
//!
//! The window's own stall line is written when the next frame begins, so a
//! hang that never lets go leaves none. Here the window marks when it goes
//! into and comes out of each call the toolkit makes to it, and a thread that
//! mostly sleeps says so in the run's log file when one of them does not end.
//!
//! Only a call under way can be stuck: a window that is idle, minimised or
//! hidden is out of both, however long it stays so. The mark is one relaxed
//! store each way; the clock is read on the watching thread alone.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

/// Where the process's one window thread marks its frames.
pub static FRAME: Heartbeat = Heartbeat::new();

/// How often the watchdog looks.
const POLL: Duration = Duration::from_secs(1);
/// How long a call may last before it is recorded as stuck.
const STUCK_AFTER: Duration = Duration::from_secs(5);
/// How long an exit waits for the watchdog's last look.
const STOP_BUDGET: Duration = Duration::from_millis(500);

/// The toolkit's two calls into the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Call {
    /// Sources, gateway and saves; a hidden window gets this one alone.
    Logic,
    /// Painting.
    Ui,
}

/// Calls begun, times four, plus which one is under way: 0 when none is.
#[derive(Debug)]
pub struct Heartbeat(AtomicU64);

/// A call under way, until this is dropped.
#[must_use]
#[derive(Debug)]
pub struct InCall<'a>(&'a Heartbeat);

impl Heartbeat {
    const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    /// `call` begins. One thread marks a heartbeat, one call at a time.
    pub fn begin(&self, call: Call) -> InCall<'_> {
        let begun = (self.0.load(Ordering::Relaxed) | 3).wrapping_add(1);
        let mark = match call {
            Call::Logic => 1,
            Call::Ui => 2,
        };
        self.0.store(begun | mark, Ordering::Relaxed);
        InCall(self)
    }
}

impl Drop for InCall<'_> {
    fn drop(&mut self) {
        let begun = self.0.0.load(Ordering::Relaxed) & !3;
        self.0.0.store(begun, Ordering::Relaxed);
    }
}

fn under_way(beat: u64) -> Option<Call> {
    match beat & 3 {
        1 => Some(Call::Logic),
        2 => Some(Call::Ui),
        _ => None,
    }
}

/// What the watchdog has to say; each once per stuck call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finding {
    Stuck(Call, Duration),
    Ended(Call, Duration),
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Stuck(call, held) | Self::Ended(call, held)) = self;
        let call = match call {
            Call::Logic => "logic",
            Call::Ui => "ui",
        };
        let seconds = held.as_secs_f64();
        match self {
            Self::Stuck(..) => write!(
                f,
                "has been stuck in the frame's `{call}` call for about {seconds:.0} s"
            ),
            Self::Ended(..) => write!(
                f,
                "came out of the frame's `{call}` call after about {seconds:.0} s"
            ),
        }
    }
}

/// The heartbeat as last seen.
#[derive(Debug, Default)]
struct Watch {
    beat: u64,
    /// How long it has stood at `beat`.
    held: Duration,
    /// The call at `beat` was recorded as stuck.
    told: bool,
}

impl Watch {
    /// Look at `beat`, `gap` after the last look. A gap far over `poll` is a
    /// machine that slept or starved this thread too, and says nothing about
    /// the window: no more than two polls of it count.
    fn look(&mut self, beat: u64, gap: Duration, limits: Limits) -> Option<Finding> {
        let held = self.held + gap.min(limits.poll * 2);
        if beat != self.beat {
            let was = under_way(self.beat).filter(|_| self.told);
            *self = Self {
                beat,
                ..Self::default()
            };
            return was.map(|call| Finding::Ended(call, held));
        }
        let call = under_way(beat)?;
        self.held = held;
        if self.told || held < limits.stuck_after {
            return None;
        }
        self.told = true;
        Some(Finding::Stuck(call, held))
    }
}

#[derive(Debug, Clone, Copy)]
struct Limits {
    poll: Duration,
    stuck_after: Duration,
}

/// The thread that watches a heartbeat, until [`Watchdog::stop`] or a drop.
pub(crate) struct Watchdog {
    stop: Sender<()>,
    /// Closed when the thread ends.
    ended: Receiver<()>,
}

impl Watchdog {
    /// Watch [`FRAME`], marked by the thread called `marked_by`, and hand
    /// each finding to `record`. `None` when the system refuses the thread.
    pub(crate) fn spawn(
        marked_by: String,
        mut record: impl FnMut(&str) + Send + 'static,
    ) -> Option<Self> {
        let limits = Limits {
            poll: POLL,
            stuck_after: STUCK_AFTER,
        };
        Self::watch(&FRAME, limits, move |finding| {
            record(&format!("thread '{marked_by}' {finding}"));
        })
    }

    fn watch(
        heartbeat: &'static Heartbeat,
        limits: Limits,
        mut record: impl FnMut(Finding) + Send + 'static,
    ) -> Option<Self> {
        let (stop, stopped) = channel();
        let (alive, ended) = channel::<()>();
        std::thread::Builder::new()
            .name("quantick-frame-watch".into())
            .spawn(move || {
                let _alive = alive;
                let mut watch = Watch::default();
                let mut looked = Instant::now();
                loop {
                    let waited = stopped.recv_timeout(limits.poll);
                    let now = Instant::now();
                    let gap = now.saturating_duration_since(looked);
                    looked = now;
                    let beat = heartbeat.0.load(Ordering::Relaxed);
                    if let Some(finding) = watch.look(beat, gap, limits) {
                        record(finding);
                    }
                    if waited != Err(RecvTimeoutError::Timeout) {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self { stop, ended })
    }

    /// Have the thread look once more and end. An exit is never held up: past
    /// a short wait the thread is left behind and ends with the process.
    pub(crate) fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.ended.recv_timeout(STOP_BUDGET);
    }
}

#[cfg(test)]
#[path = "frame_hang_tests.rs"]
mod frame_hang_tests;
