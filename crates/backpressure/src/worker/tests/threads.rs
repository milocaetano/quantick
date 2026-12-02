//! The host a test runs workers on: plain threads, the monotonic clock, and
//! a progress port reading it.

use super::WorkerThreads;
use crate::progress::{ProgressClock, WorkerProgress};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Instant;

/// Plain named threads and the monotonic clock.
pub struct TestThreads;

impl WorkerThreads for TestThreads {
    fn start(name: &'static str, body: Box<dyn FnOnce() + Send>) -> JoinHandle<()> {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)
            .expect("spawn a test worker thread")
    }

    fn now() -> Instant {
        Instant::now()
    }
}

/// Elapsed time since the worker started, as the window's clock reads it.
struct Monotonic(Instant);
impl ProgressClock for Monotonic {
    fn now_ns(&self) -> Option<u64> {
        self.0.elapsed().as_nanos().try_into().ok()
    }
}

/// A worker's progress on the monotonic clock.
pub fn monotonic() -> WorkerProgress {
    WorkerProgress::with_clock(Arc::new(Monotonic(Instant::now())))
}
