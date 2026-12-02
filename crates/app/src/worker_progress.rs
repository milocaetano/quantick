//! The worker progress port, `quantick_backpressure::progress`, on the clock
//! this window installs, and the threads its workers run on.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) use quantick_backpressure::progress::*;
use quantick_backpressure::worker::WorkerThreads;

/// Elapsed time since the worker started: bounded, nonblocking, and never a
/// wall-clock reading.
struct Monotonic(Instant);
impl ProgressClock for Monotonic {
    fn now_ns(&self) -> Option<u64> {
        self.0.elapsed().as_nanos().try_into().ok()
    }
}

/// A worker's progress on the monotonic clock.
pub(crate) fn monotonic() -> WorkerProgress {
    WorkerProgress::with_clock(Arc::new(Monotonic(Instant::now())))
}

/// How long a worker holding unfinished output waits for more input before
/// publishing it: longer than ordinary inter-frame packet gaps.
const IDLE_WAIT: Duration = Duration::from_millis(250);

/// The window's worker threads: named OS threads and the monotonic clock.
pub(crate) struct OsThreads;
impl WorkerThreads for OsThreads {
    fn start(name: &'static str, body: Box<dyn FnOnce() + Send>) -> JoinHandle<()> {
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)
            .unwrap_or_else(|error| panic!("spawn {name}: {error}"))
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
