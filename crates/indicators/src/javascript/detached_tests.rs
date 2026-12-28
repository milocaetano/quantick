#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::Detached;
use crate::javascript::fake::FAKE_RUNTIME;
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

thread_local! {
    static HELD: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::new(Vec::new());
}

/// The fake engine, holding each detached job until the test runs it.
struct Held;

impl ScriptRuntime for Held {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        FAKE_RUNTIME.load(source, limits)
    }

    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        HELD.with(|held| held.borrow_mut().push(job));
    }
}

fn run_held() {
    for job in HELD.with(|held| std::mem::take(&mut *held.borrow_mut())) {
        job();
    }
}

/// A job of `steps` steps that stops when cancelled; `ran` counts them.
fn counting(steps: usize, ran: &Arc<AtomicUsize>) -> Detached<usize> {
    let ran = Arc::clone(ran);
    Detached::start(
        &Held,
        || usize::MAX,
        move |progress| {
            for _ in 0..steps {
                if progress.cancelled() {
                    return None;
                }
                ran.fetch_add(1, Ordering::AcqRel);
                progress.advance(1);
            }
            Some(steps)
        },
    )
}

#[test]
fn the_default_engine_answers_at_once() {
    let job = Detached::start(
        &FAKE_RUNTIME,
        || 0,
        |progress| {
            progress.advance(3);
            Some(7)
        },
    );
    assert_eq!(job.done(), 3);
    assert_eq!(job.take(), Some(7));
    assert_eq!(job.take(), None, "answered once");
}

#[test]
fn a_held_job_answers_only_once_it_ran() {
    let ran = Arc::new(AtomicUsize::new(0));
    let job = counting(5, &ran);
    assert_eq!((job.done(), job.take()), (0, None));
    run_held();
    assert_eq!((job.done(), job.take()), (5, Some(5)));
}

#[test]
fn a_dropped_handle_stops_the_job() {
    let ran = Arc::new(AtomicUsize::new(0));
    drop(counting(5, &ran));
    run_held();
    assert_eq!(ran.load(Ordering::Acquire), 0);
}

#[test]
fn a_job_that_unwinds_or_is_dropped_answers_what_lost_gives() {
    let job = Detached::start(
        &Held,
        || 42,
        |_| -> Option<i32> { panic!("the host broke") },
    );
    for held in HELD.with(|held| std::mem::take(&mut *held.borrow_mut())) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(held));
    }
    assert_eq!(job.take(), Some(42));

    let job = Detached::start(&Held, || 43, |_| -> Option<i32> { None });
    HELD.with(|held| held.borrow_mut().clear());
    assert_eq!(job.take(), Some(43), "dropped before it ran");
}
