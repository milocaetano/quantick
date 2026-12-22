//! The JavaScript engine the shell injects behind the `ScriptRuntime` port
//! (in `indicators`). The core holds only the port; this is the one place
//! the engine is chosen.
//!
//! Fuel bounds a script's work in engine steps, but a builtin such as
//! `Array.prototype.join` runs long inside one step. So each loaded script
//! runs on its own thread, and a load or a hook call that runs past
//! [`DEADLINE`] answers `OutOfTime`, then and on every later call; the engine
//! is told to stop at its next poll, and the thread ends there.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use quantick_script_js::QuickJs;
use quantick_strategy::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use serde_json::Value;

/// The longest a load or a hook call may run, counted from when its thread
/// starts it: a thousand times a typical hook call, and about the time the
/// slowest interpreted runaway takes to spend one bar's `BAR_FUEL`, so such a
/// runaway may end either way.
pub const DEADLINE: Duration = Duration::from_millis(20);

/// How long the tab waits for the OS to start a script thread's work. A
/// thread not yet run is no runaway, so the deadline waits for it.
const START_GRACE: Duration = Duration::from_secs(1);

/// The longest a blocked wait may overshoot, and the step the wait polls in
/// once the deadline is closer than that.
const TIMER_TICK: Duration = Duration::from_millis(16);
const LAST_TICK_STEP: Duration = Duration::from_millis(1);

/// Script threads that missed their deadline and are still inside a builtin.
/// Past this many, a load is refused rather than adding a thread that may
/// spin beside them.
const MAX_ABANDONED: usize = 4;

static ABANDONED: AtomicUsize = AtomicUsize::new(0);

/// A script thread's state.
const RUNNING: u8 = 0;
const ABANDONED_BY_TAB: u8 = 1;
const ENDED: u8 = 2;

const THREAD_ENDED: &str = "the script's thread ended without an answer";

type Request = (String, Value, u64);
type Answer = Result<Value, ScriptFault>;

/// The engine alarms, strategies and indicators run their JavaScript on.
#[must_use]
pub fn script_runtime() -> &'static dyn ScriptRuntime {
    &Deadlined
}

/// QuickJS, each script on its own thread, every load and call under
/// [`DEADLINE`].
struct Deadlined;

/// What the tab and a script thread share.
#[derive(Default)]
struct Shared {
    state: AtomicU8,
    /// When the thread started the load or call the tab waits on; `None`
    /// until it has.
    started: Mutex<Option<Instant>>,
}

impl Shared {
    fn started(&self) -> Option<Instant> {
        *self.started.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_started(&self, at: Option<Instant>) {
        *self.started.lock().unwrap_or_else(PoisonError::into_inner) = at;
    }
}

impl ScriptRuntime for Deadlined {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        if ABANDONED.load(Ordering::SeqCst) >= MAX_ABANDONED {
            return Err(ScriptFault::OutOfTime);
        }
        let shared = Arc::new(Shared::default());
        let (requests, inbox) = mpsc::channel();
        let (outbox, answers) = mpsc::channel();
        let source = source.to_owned();
        let thread_shared = Arc::clone(&shared);
        thread::Builder::new()
            .name("script".to_owned())
            .spawn(move || serve(&source, limits, &thread_shared, &inbox, &outbox))
            .map_err(|_| ScriptFault::OutOfMemory)?;
        let mut script = OnItsThread {
            requests,
            answers,
            shared,
            ended: None,
        };
        script.answer()?;
        Ok(Box::new(script))
    }
}

/// The script thread: loads `source`, then answers each hook call until the
/// tab drops its end.
fn serve(
    source: &str,
    limits: ScriptLimits,
    shared: &Arc<Shared>,
    inbox: &Receiver<Request>,
    outbox: &Sender<Answer>,
) {
    let stop_shared = Arc::clone(shared);
    let stop = move || stop_shared.state.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
    shared.set_started(Some(Instant::now()));
    match QuickJs::load_until(source, limits, stop) {
        Ok(mut script) => {
            if outbox.send(Ok(Value::Null)).is_ok() {
                while let Ok((hook, input, fuel)) = inbox.recv() {
                    shared.set_started(Some(Instant::now()));
                    let answer = script.call(&hook, &input, fuel);
                    let abandoned = shared.state.load(Ordering::SeqCst) == ABANDONED_BY_TAB;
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
    if shared.state.swap(ENDED, Ordering::SeqCst) == ABANDONED_BY_TAB {
        ABANDONED.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The tab's end of a script thread.
struct OnItsThread {
    requests: Sender<Request>,
    answers: Receiver<Answer>,
    shared: Arc<Shared>,
    /// Set once the thread can no longer answer: every later call gets it.
    ended: Option<ScriptFault>,
}

impl OnItsThread {
    /// The thread's answer to the load or call it was given last, or
    /// `OutOfTime` once that has run past [`DEADLINE`].
    fn answer(&mut self) -> Answer {
        let asked = Instant::now();
        let fault = loop {
            let now = Instant::now();
            let until = match self.shared.started() {
                Some(at) => at + DEADLINE,
                None if now < asked + START_GRACE => now + DEADLINE,
                None => break self.abandon(),
            };
            let Some(left) = until
                .checked_duration_since(now)
                .filter(|left| !left.is_zero())
            else {
                // The tab itself may wake late: an answer already sent
                // counts.
                if let Ok(answer) = self.answers.try_recv() {
                    return answer;
                }
                break self.abandon();
            };
            match self.receive(left) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    break ScriptFault::Thrown {
                        message: THREAD_ENDED.to_owned(),
                        lines: Vec::new(),
                    };
                }
            }
        };
        self.ended = Some(fault.clone());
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

    /// Tells the thread's engine to stop at its next poll, and counts the
    /// thread until it ends.
    fn abandon(&self) -> ScriptFault {
        // Counted before the thread can see the flag, so its count down never
        // comes first.
        ABANDONED.fetch_add(1, Ordering::SeqCst);
        let flagged = self.shared.state.compare_exchange(
            RUNNING,
            ABANDONED_BY_TAB,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        if flagged.is_err() {
            ABANDONED.fetch_sub(1, Ordering::SeqCst);
        }
        ScriptFault::OutOfTime
    }
}

impl Script for OnItsThread {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Answer {
        if let Some(fault) = &self.ended {
            return Err(fault.clone());
        }
        self.shared.set_started(None);
        // A thread that ended drops its inbox; the answer then reads it as
        // disconnected.
        let _ = self.requests.send((hook.to_owned(), input.clone(), fuel));
        self.answer()
    }
}

#[cfg(test)]
#[path = "scripts_tests.rs"]
mod tests;
