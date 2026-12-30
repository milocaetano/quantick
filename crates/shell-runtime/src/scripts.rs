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
//!
//! **A stuck script stops no other.** A builtin that does neither, such as a
//! long search, cannot be ended: its thread keeps a core until the builtin is
//! done, which may be never, or until the process ends. So a text with such a
//! thread is not loaded again ([`Stopping`]), and after [`MAX_STUCK`] such
//! texts none is. Only loads are refused: each script loaded before can still
//! add one such thread, so 16 watched locks may add 16.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use quantick_platform::thread_cpu_time;
use quantick_script_js::QuickJs;
use quantick_strategy::script_runtime::{
    Begun, Script, ScriptFault, ScriptLimits, ScriptRuntime, TimeSpent,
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

/// How many texts may be stuck inside a builtin before no script is loaded:
/// each may hold a core.
const MAX_STUCK: usize = 4;

/// How long a load waits for a thread told to stop, before its text counts as
/// stuck: a thread outside a builtin ends in well under a millisecond once it
/// has a core.
const STOP_GRACE: Duration = Duration::from_millis(200);

/// The threads told to stop that have not ended yet.
struct Stopping(Mutex<Vec<StoppingThread>>);

struct StoppingThread {
    source: Arc<str>,
    since: Instant,
    state: Arc<AtomicU8>,
    /// Told so by a drop while it loaded, and not for being late.
    dropped: bool,
}

impl StoppingThread {
    /// Whether it still holds its text back. A dropped load most likely ends in
    /// a moment, so it does so only once it has not.
    fn stuck(&self) -> bool {
        !self.dropped || self.since.elapsed() >= STOP_GRACE
    }
}

impl Stopping {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn threads(&self) -> MutexGuard<'_, Vec<StoppingThread>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why `source` may not be loaded now, and since when its newest thread, or
    /// everyone's, is told to stop.
    fn refusal(&self, source: &str) -> Option<(String, Instant)> {
        let threads = self.threads();
        let stuck = || threads.iter().filter(|thread| thread.stuck());
        let own = stuck().filter(|thread| &*thread.source == source);
        if let Some(newest) = own.map(|thread| thread.since).max() {
            return Some((OWN_THREAD_STUCK.to_owned(), newest));
        }
        let texts: BTreeSet<&str> = stuck().map(|thread| &*thread.source).collect();
        if texts.len() < MAX_STUCK {
            return None;
        }
        let newest = stuck().map(|thread| thread.since).max();
        let refusal = format!("{MAX_STUCK} scripts {OTHERS_STUCK}");
        Some((refusal, newest.unwrap_or_else(Instant::now)))
    }

    /// Waits up to [`STOP_GRACE`] until `source` may be loaded.
    fn room_for(&self, source: &str) -> Result<(), ScriptFault> {
        while let Some((refusal, newest)) = self.refusal(source) {
            if newest.elapsed() >= STOP_GRACE {
                return Err(host(refusal));
            }
            thread::sleep(LAST_TICK_STEP);
        }
        Ok(())
    }
}

static STOPPING: Stopping = Stopping::new();

/// The same for the watched lock scripts, counted on its own: stuck locks
/// never stop an alarm or a strategy from loading, nor these a lock.
static LOCKS_STOPPING: Stopping = Stopping::new();

/// The same for the lock scripts asked without an order: one stuck there never
/// stops a lock an order waits for from loading.
static HINTS_STOPPING: Stopping = Stopping::new();

/// A script thread's state.
const RUNNING: u8 = 0;
const ABANDONED_BY_TAB: u8 = 1;
const ENDED: u8 = 2;

const THREAD_ENDED: &str = "the script's thread ended without an answer";
const OWN_THREAD_STUCK: &str = "this script ran out of time and its last step, which cannot be stopped, still runs; it is loaded again once that ends, so change the script or restart quantick";
const OTHERS_STUCK: &str = "ran out of time and their last steps, which cannot be stopped, still run; scripts load again once one ends, or after a restart of quantick";
const STARVED: &str = "the script's thread got no core for 5 s";

type Request = (String, Value, u64);
type Answer = Result<Value, ScriptFault>;
/// An answer and when the script thread gave it.
type Dated = (Answer, Instant);

/// The engine alarms, strategies and indicators run their JavaScript on.
#[must_use]
pub fn script_runtime() -> &'static dyn ScriptRuntime {
    &SCRIPTS
}

/// The engine watched lock scripts run on: the same one, its stuck scripts
/// counted apart from every other's. A job the OS starts no thread for is
/// dropped, never run in line: the caller's thread is the one orders go from.
#[must_use]
pub fn lock_script_runtime() -> &'static dyn ScriptRuntime {
    &LOCKS
}

/// [`lock_script_runtime`] for a question without an order, its stuck scripts
/// counted apart too.
#[must_use]
pub fn lock_hint_runtime() -> &'static dyn ScriptRuntime {
    &HINTS
}

/// The engine a plugin's panel screen runs on, its stuck scripts counted apart:
/// no screen stops a lock from loading.
#[must_use]
pub fn panel_script_runtime() -> &'static dyn ScriptRuntime {
    &PANELS
}

/// What a screen's load or call may spend: the lock scripts' limits.
pub const PANEL_LIMITS: ScriptLimits = ScriptLimits {
    fuel: 8,
    memory_bytes: 4 * 1024 * 1024,
};

static PANELS_STOPPING: Stopping = Stopping::new();

static PANELS: Deadlined = Deadlined {
    stopping: &PANELS_STOPPING,
    in_line: false,
};

/// QuickJS, each script on its own thread, every load and call under
/// [`DEADLINE`].
struct Deadlined {
    /// The threads that missed it.
    stopping: &'static Stopping,
    /// Whether a detached job runs in line when the OS starts no thread.
    in_line: bool,
}

static SCRIPTS: Deadlined = Deadlined {
    stopping: &STOPPING,
    in_line: true,
};

static LOCKS: Deadlined = Deadlined {
    stopping: &LOCKS_STOPPING,
    in_line: false,
};

static HINTS: Deadlined = Deadlined {
    stopping: &HINTS_STOPPING,
    in_line: false,
};

fn host(message: String) -> ScriptFault {
    ScriptFault::Host { message }
}

impl Deadlined {
    /// A thread that runs `source`, and what it comes to not waited for.
    fn start(&self, source: &str, limits: ScriptLimits) -> Result<OnItsThread, ScriptFault> {
        let stopping = self.stopping;
        let state = Arc::new(AtomicU8::new(RUNNING));
        let (requests, inbox) = mpsc::channel();
        let (outbox, answers) = mpsc::channel();
        let source: Arc<str> = source.into();
        let text = Arc::clone(&source);
        let ends = Ends(Arc::clone(&state), stopping);
        let thread = thread::Builder::new()
            .name("script".to_owned())
            .spawn(move || serve(&text, limits, ends, &inbox, &outbox))
            .map_err(|error| host(format!("the script's thread did not start: {error}")))?;
        Ok(OnItsThread {
            requests: Ok(requests),
            answers,
            loading: true,
            source,
            state,
            stopping,
            thread,
            fuel: limits.fuel.max(1),
        })
    }
}

impl ScriptRuntime for Deadlined {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        self.stopping.room_for(source)?;
        let mut script = self.start(source, limits)?;
        script.loaded(None)?;
        Ok(Box::new(script))
    }

    fn load_ahead(
        &self,
        source: &str,
        limits: ScriptLimits,
    ) -> Result<Box<dyn Script>, ScriptFault> {
        if let Some((refusal, _)) = self.stopping.refusal(source) {
            return Err(host(refusal));
        }
        Ok(Box::new(self.start(source, limits)?))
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
    outbox: &Sender<Dated>,
) {
    let stop_state = Arc::clone(&ends.0);
    let stop = move || stop_state.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
    match QuickJs::load_until(source, limits, stop) {
        Ok(mut script) => {
            if outbox.send((Ok(Value::Null), Instant::now())).is_ok() {
                while let Ok((hook, input, fuel)) = inbox.recv() {
                    let answer = script.call(&hook, &input, fuel);
                    let abandoned = ends.0.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
                    if abandoned || outbox.send((answer, Instant::now())).is_err() {
                        break;
                    }
                }
            }
        }
        Err(fault) => {
            let _ = outbox.send((Err(fault), Instant::now()));
        }
    }
}

/// Marks the script thread ended when it returns or panics, and takes it off
/// the threads told to stop.
struct Ends(Arc<AtomicU8>, &'static Stopping);

impl Drop for Ends {
    fn drop(&mut self) {
        if self.0.swap(ENDED, Ordering::SeqCst) == ABANDONED_BY_TAB {
            let mut threads = self.1.threads();
            threads.retain(|thread| !Arc::ptr_eq(&thread.state, &self.0));
        }
    }
}

/// The tab's end of a script thread.
struct OnItsThread {
    /// The thread's inbox, or the fault every later call gets once the
    /// thread can no longer answer. Dropping the inbox ends a thread that
    /// answered too late.
    requests: Result<Sender<Request>, ScriptFault>,
    answers: Receiver<Dated>,
    /// The load's own answer was not taken yet.
    loading: bool,
    source: Arc<str>,
    state: Arc<AtomicU8>,
    /// Where the thread is listed once it is abandoned.
    stopping: &'static Stopping,
    thread: JoinHandle<()>,
    /// The load's fuel: a call given n times it gets n [`DEADLINE`]s.
    fuel: u64,
}

impl OnItsThread {
    /// Waits for the load once, `until` at the latest when it is given.
    fn loaded(&mut self, until: Option<Instant>) -> Result<(), ScriptFault> {
        if std::mem::take(&mut self.loading) {
            let loaded = self.answer(Duration::ZERO, DEADLINE, until);
            if let Err(fault) = loaded {
                // A load that ended too late goes on to the call that waits
                // behind it, which nobody watches any more.
                self.abandon(false);
                return Err(fault);
            }
        }
        Ok(())
    }

    /// The thread's answer to the load or call it was given last;
    /// `OutOfTime` once that has spent `deadline` past `since`, the
    /// thread's CPU time when it was asked, or a host fault after
    /// [`STALL_LIMIT`] short of it. An answer given after `until` is dropped,
    /// and reads `Late`; one given in time counts, however late the tab wakes.
    fn answer(&mut self, since: Duration, deadline: Duration, until: Option<Instant>) -> Answer {
        let asked = Instant::now();
        let fault = loop {
            let waited = asked.elapsed();
            let spent =
                thread_cpu_time(&self.thread).map_or(waited, |now| now.saturating_sub(since));
            let in_time = until.map(|until| until.saturating_duration_since(Instant::now()));
            let left = deadline
                .saturating_sub(spent)
                .min(STALL_LIMIT.saturating_sub(waited))
                .min(in_time.unwrap_or(STALL_LIMIT));
            let received = if left.is_zero() {
                // The tab itself may wake late: an answer already sent
                // counts.
                match self.answers.try_recv() {
                    Ok(answer) => Ok(answer),
                    Err(TryRecvError::Empty) => {
                        self.abandon(false);
                        break if spent >= deadline {
                            ScriptFault::OutOfTime {
                                measured: Some(TimeSpent {
                                    spent,
                                    limit: deadline,
                                }),
                            }
                        } else if in_time.is_some_and(|left| left.is_zero()) {
                            ScriptFault::Late
                        } else {
                            host(STARVED.to_owned())
                        };
                    }
                    Err(TryRecvError::Disconnected) => Err(RecvTimeoutError::Disconnected),
                }
            } else {
                self.receive(left)
            };
            match received {
                Ok((_, given)) if until.is_some_and(|until| given > until) => {
                    break ScriptFault::Late;
                }
                Ok((answer, _)) => return answer,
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
    fn receive(&self, left: Duration) -> Result<Dated, RecvTimeoutError> {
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
    /// allocation, and lists the thread until it ends.
    fn abandon(&self, dropped: bool) {
        // Held until it is listed, so the thread never takes itself off first.
        let mut threads = self.stopping.threads();
        let flagged = self.state.compare_exchange(
            RUNNING,
            ABANDONED_BY_TAB,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if flagged.is_ok() {
            threads.push(StoppingThread {
                source: Arc::clone(&self.source),
                since: Instant::now(),
                state: Arc::clone(&self.state),
                dropped,
            });
        }
    }

    /// Hands the thread a call; its CPU time before it, and the call's
    /// deadline.
    fn send(
        &self,
        hook: &str,
        input: Value,
        fuel: u64,
    ) -> Result<(Duration, Duration), ScriptFault> {
        let requests = self.requests.as_ref().map_err(Clone::clone)?;
        // Read while the thread waits for the request, so its CPU time from
        // here on is the call's.
        let since = thread_cpu_time(&self.thread).unwrap_or_default();
        // A thread that ended drops its inbox; the answer then reads it as
        // disconnected.
        let _ = requests.send((hook.to_owned(), input, fuel));
        let loads = u32::try_from(fuel.div_ceil(self.fuel)).unwrap_or(u32::MAX);
        let deadline = DEADLINE.saturating_mul(loads.max(1));
        Ok((since, deadline.min(MAX_CALL_DEADLINE)))
    }
}

impl Script for OnItsThread {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Answer {
        self.loaded(None)?;
        let (since, deadline) = self.send(hook, input.clone(), fuel)?;
        self.answer(since, deadline, None)
    }

    fn begin(mut self: Box<Self>, hook: &str, input: Value, fuel: u64) -> Begun {
        let sent = self.send(hook, input, fuel);
        Box::new(move |until| {
            let (mut since, deadline) = sent?;
            if self.loading {
                // The call waits behind the load, whose time is not the call's.
                self.loaded(Some(until))?;
                since = thread_cpu_time(&self.thread).unwrap_or_default();
            }
            self.answer(since, deadline, Some(until))
        })
    }
}

/// One dropped inside its load is told to stop, and listed until it does.
impl Drop for OnItsThread {
    fn drop(&mut self) {
        // One whose load is done waits for calls, and ends by itself now.
        if self.loading && self.answers.try_recv().is_err() {
            self.abandon(true);
        }
    }
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod tests;
