//! The host a test runs workers on: plain threads, the monotonic clock, and
//! a progress port reading it.

use super::WorkerThreads;
use crate::progress::{ProgressClock, WorkerProgress};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The window's idle wait: long enough that ordinary inter-frame packet
/// gaps are not idle.
pub const IDLE_WAIT: Duration = Duration::from_millis(250);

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

    fn recv_or_idle<M>(inbox: &Receiver<M>) -> Result<Option<M>, RecvError> {
        match inbox.recv_timeout(IDLE_WAIT) {
            Ok(message) => Ok(Some(message)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(RecvError),
        }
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
