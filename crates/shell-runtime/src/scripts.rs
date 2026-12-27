//! The JavaScript engine the shell injects behind the `ScriptRuntime` port
//! (in `indicators`). The core holds only the port; this is the one place
//! the engine is chosen.
//!
//! Fuel bounds a script's work in engine steps, but a builtin such as
//! `Array.prototype.join` runs long inside one step. So each loaded script
//! runs on its own thread, and a load or a hook call that spends
//! [`DEADLINE`] of that thread's CPU time per load's fuel it was given
//! answers `OutOfTime`, then and on every later call; the engine is told to
//! stop at its next poll or large allocation, and the thread ends there.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use quantick_platform::thread_cpu_time;
use quantick_script_js::QuickJs;
use quantick_strategy::script_runtime::{
    Script, ScriptFault, ScriptLimits, ScriptRuntime, TimeSpent,
};
use serde_json::Value;

/// The most CPU time a load, or a hook call given the load's fuel, may spend
/// on its thread, so a busy machine's preemption never counts: a thousand
/// times a typical hook call, and about the time the slowest interpreted
/// runaway takes to spend one bar's `BAR_FUEL`, so such a runaway may end
/// either way. A call given n times the load's fuel, such as a batch of n
/// bars, may spend n of these, up to [`MAX_CALL_DEADLINE`]. Where the OS
/// reads no thread CPU time, the wall time since the call counts instead.
pub const DEADLINE: Duration = Duration::from_millis(20);

/// The most CPU time any one call may spend, so a runaway batch holds the
/// indicator thread no longer; the batch then reruns one bar a call.
const MAX_CALL_DEADLINE: Duration = Duration::from_millis(200);

/// The longest the tab waits on a load or a call whatever its CPU time, for
/// a thread the OS leaves without a core.
const STALL_LIMIT: Duration = Duration::from_secs(5);

/// The longest a blocked wait may overshoot, and the step the wait polls in
/// once the deadline is closer than that.
const TIMER_TICK: Duration = Duration::from_millis(16);
const LAST_TICK_STEP: Duration = Duration::from_millis(1);

/// Script threads that missed their deadline and are still inside a builtin.
/// Past this many, a load is refused rather than adding a thread that may
/// spin beside them.
const MAX_ABANDONED: usize = 4;

static ABANDONED: AtomicUsize = AtomicUsize::new(0);

/// The same count for the watched lock scripts, held to [`MAX_ABANDONED`] on
/// its own: one that hangs never stops an alarm or a strategy from loading.
static LOCKS_ABANDONED: AtomicUsize = AtomicUsize::new(0);

/// A script thread's state.
const RUNNING: u8 = 0;
const ABANDONED_BY_TAB: u8 = 1;
const ENDED: u8 = 2;

const THREAD_ENDED: &str = "the script's thread ended without an answer";
const STARVED: &str = "the script's thread got no core for 5 s";

type Request = (String, Value, u64);
type Answer = Result<Value, ScriptFault>;

/// The engine alarms, strategies and indicators run their JavaScript on.
#[must_use]
pub fn script_runtime() -> &'static dyn ScriptRuntime {
    static SCRIPTS: Deadlined = Deadlined {
        abandoned: &ABANDONED,
        in_line: true,
    };
    &SCRIPTS
}

/// The engine watched lock scripts run on: the same one, its stuck scripts
/// counted apart from every other's. A job the OS starts no thread for is
/// dropped, never run in line: the caller's thread is the one orders go from.
#[must_use]
pub fn lock_script_runtime() -> &'static dyn ScriptRuntime {
    static LOCKS: Deadlined = Deadlined {
        abandoned: &LOCKS_ABANDONED,
        in_line: false,
    };
    &LOCKS
}

/// QuickJS, each script on its own thread, every load and call under
/// [`DEADLINE`].
struct Deadlined {
    /// Where the scripts that missed it are counted.
    abandoned: &'static AtomicUsize,
    /// Whether a detached job runs in line when the OS starts no thread.
    in_line: bool,
}

fn host(message: String) -> ScriptFault {
    ScriptFault::Host { message }
}

impl ScriptRuntime for Deadlined {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        let abandoned = self.abandoned;
        if abandoned.load(Ordering::SeqCst) >= MAX_ABANDONED {
            return Err(host(format!(
                "{MAX_ABANDONED} scripts that ran out of time are still stopping"
            )));
        }
        let state = Arc::new(AtomicU8::new(RUNNING));
        let (requests, inbox) = mpsc::channel();
        let (outbox, answers) = mpsc::channel();
        let source = source.to_owned();
        let ends = Ends(Arc::clone(&state), abandoned);
        let thread = thread::Builder::new()
            .name("script".to_owned())
            .spawn(move || serve(&source, limits, ends, &inbox, &outbox))
            .map_err(|error| host(format!("the script's thread did not start: {error}")))?;
        let mut script = OnItsThread {
            requests: Ok(requests),
            answers,
            state,
            abandoned,
            thread,
            fuel: limits.fuel.max(1),
        };
        script.answer(Duration::ZERO, DEADLINE)?;
        Ok(Box::new(script))
    }

    /// On a thread of its own, so an armed script's warm-up never holds the
    /// frame.
    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        detach_by(job, self.in_line, |job| {
            crate::threads::spawn_detached("script warm-up", job)
        });
    }
}

/// Run `job` where `start` puts it. When that fails it runs here if
/// `in_line`, and is dropped otherwise.
fn detach_by(
    job: Box<dyn FnOnce() + Send>,
    in_line: bool,
    start: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) {
    let held = Arc::new(Mutex::new(Some(job)));
    let on_thread = Arc::clone(&held);
    let started = start(Box::new(move || {
        let job = on_thread.lock().ok().and_then(|mut job| job.take());
        if let Some(job) = job {
            job();
        }
    }));
    if started.is_err() && in_line {
        let job = held.lock().ok().and_then(|mut job| job.take());
        if let Some(job) = job {
            job();
        }
    }
}

/// The script thread: loads `source`, then answers each hook call until the
/// tab drops its end.
fn serve(
    source: &str,
    limits: ScriptLimits,
    ends: Ends,
    inbox: &Receiver<Request>,
    outbox: &Sender<Answer>,
) {
    let stop_state = Arc::clone(&ends.0);
    let stop = move || stop_state.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
    match QuickJs::load_until(source, limits, stop) {
        Ok(mut script) => {
            if outbox.send(Ok(Value::Null)).is_ok() {
                while let Ok((hook, input, fuel)) = inbox.recv() {
                    let answer = script.call(&hook, &input, fuel);
                    let abandoned = ends.0.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
                    if abandoned || outbox.send(answer).is_err() {
                        break;
                    }
                }
            }
        }
        Err(fault) => {
            let _ = outbox.send(Err(fault));
        }
    }
}

/// Marks the script thread ended when it returns or panics, and counts it
/// down if the tab abandoned it.
struct Ends(Arc<AtomicU8>, &'static AtomicUsize);

impl Drop for Ends {
    fn drop(&mut self) {
        if self.0.swap(ENDED, Ordering::SeqCst) == ABANDONED_BY_TAB {
            self.1.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// The tab's end of a script thread.
struct OnItsThread {
    /// The thread's inbox, or the fault every later call gets once the
    /// thread can no longer answer. Dropping the inbox ends a thread that
    /// answered too late.
    requests: Result<Sender<Request>, ScriptFault>,
    answers: Receiver<Answer>,
    state: Arc<AtomicU8>,
    /// Where the thread is counted once it is abandoned.
    abandoned: &'static AtomicUsize,
    thread: JoinHandle<()>,
    /// The load's fuel: a call given n times it gets n [`DEADLINE`]s.
    fuel: u64,
}

impl OnItsThread {
    /// The thread's answer to the load or call it was given last;
    /// `OutOfTime` once that has spent `deadline` past `since`, the
    /// thread's CPU time when it was asked, or a host fault after
    /// [`STALL_LIMIT`] short of it.
    fn answer(&mut self, since: Duration, deadline: Duration) -> Answer {
        let asked = Instant::now();
        let fault = loop {
            let waited = asked.elapsed();
            let spent =
                thread_cpu_time(&self.thread).map_or(waited, |now| now.saturating_sub(since));
            let left = deadline
                .saturating_sub(spent)
                .min(STALL_LIMIT.saturating_sub(waited));
            let received = if left.is_zero() {
                // The tab itself may wake late: an answer already sent
                // counts.
                match self.answers.try_recv() {
                    Ok(answer) => Ok(answer),
                    Err(TryRecvError::Empty) => {
                        self.abandon();
                        break if spent < deadline {
                            host(STARVED.to_owned())
                        } else {
                            ScriptFault::OutOfTime {
                                measured: Some(TimeSpent {
                                    spent,
                                    limit: deadline,
                                }),
                            }
                        };
                    }
                    Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
                }
            } else {
                self.receive(left)
            };
            match received {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break host(THREAD_ENDED.to_owned()),
            }
        };
        self.requests = Err(fault.clone());
        Err(fault)
    }

    /// Waits up to `left` for the answer. A blocked wait may wake as late as
    /// the OS's next timer tick, about 15.6 ms on Windows, so the last tick's
    /// worth is spent in short sleeps instead, which std keeps precise.
    fn receive(&self, left: Duration) -> Result<Answer, RecvTimeoutError> {
        if let Some(blocked) = left.checked_sub(TIMER_TICK).filter(|wait| !wait.is_zero()) {
            return self.answers.recv_timeout(blocked);
        }
        match self.answers.try_recv() {
            Ok(answer) => Ok(answer),
            Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
            Err(TryRecvError::Empty) => {
                thread::sleep(left.min(LAST_TICK_STEP));
                Err(RecvTimeoutError::Timeout)
            }
        }
    }

    /// Tells the thread's engine to stop at its next poll or large
    /// allocation, and counts the thread until it ends.
    fn abandon(&self) {
        // Counted before the thread can see the flag, so its count down never
        // comes first.
        self.abandoned.fetch_add(1, Ordering::SeqCst);
        let flagged = self.state.compare_exchange(
            RUNNING,
            ABANDONED_BY_TAB,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if flagged.is_err() {
            self.abandoned.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Script for OnItsThread {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Answer {
        let requests = self.requests.as_ref().map_err(Clone::clone)?;
        // Read while the thread waits for the request, so its CPU time from
        // here on is the call's.
        let since = thread_cpu_time(&self.thread).unwrap_or_default();
        // A thread that ended drops its inbox; the answer then reads it as
        // disconnected.
        let _ = requests.send((hook.to_owned(), input.clone(), fuel));
        let loads = u32::try_from(fuel.div_ceil(self.fuel)).unwrap_or(u32::MAX);
        let deadline = DEADLINE.saturating_mul(loads.max(1));
        self.answer(since, deadline.min(MAX_CALL_DEADLINE))
    }
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod tests;
