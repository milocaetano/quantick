//! The worker-thread port. A crate below the shell layer describes what its worker
//! does and when one starts; the host that may own threads and a clock
//! starts it and tells it the time.

use crate::progress::{ProgressClock, WorkerProgress};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvError};
use std::time::Instant;

/// The host a worker runs on: the window in production, a test's own
/// threads under test. One host supplies the threads, the worker's clock
/// and, through [`WorkerProgress::on`], its progress clock.
pub trait WorkerThreads: 'static {
    /// Run `body` on a new thread named `name`, or say why the host could
    /// not start one.
    ///
    /// # Errors
    ///
    /// The host's refusal to start a thread.
    fn try_start(
        name: &'static str,
        body: Box<dyn FnOnce() + Send>,
    ) -> std::io::Result<Box<dyn WorkerLife>>;
    /// Run `body` on a new thread named `name`.
    ///
    /// # Panics
    ///
    /// When the host cannot start a thread.
    #[allow(
        clippy::panic,
        reason = "documented contract: callers that cannot recover use start; fallible callers use try_start"
    )]
    fn start(name: &'static str, body: Box<dyn FnOnce() + Send>) -> Box<dyn WorkerLife> {
        Self::try_start(name, body).unwrap_or_else(|error| panic!("spawn {name}: {error}"))
    }
    /// The host's monotonic clock, for cadence and diagnostic timings.
    fn now() -> Instant;
    /// The next message on `inbox`, or `None` once the host's idle wait
    /// passes with nothing sent: a worker holding unfinished output asks
    /// this instead of blocking, so a quiet source still gets it published.
    ///
    /// # Errors
    ///
    /// [`RecvError`] once every sender is gone.
    fn recv_or_idle<M>(inbox: &Receiver<M>) -> Result<Option<M>, RecvError>;
}

/// A started worker, as its host reports it. What the handle is stays the
/// host's.
pub trait WorkerLife: Send + Sync {
    /// Whether the worker's body has returned or unwound.
    fn is_finished(&self) -> bool;
}

impl WorkerLife for std::thread::JoinHandle<()> {
    fn is_finished(&self) -> bool {
        Self::is_finished(self)
    }
}

/// Elapsed time on `T`'s clock since the progress was made: bounded,
/// nonblocking, and never a wall-clock reading.
struct HostClock<T> {
    since: Instant,
    host: PhantomData<fn() -> T>,
}

impl<T: WorkerThreads> ProgressClock for HostClock<T> {
    fn now_ns(&self) -> Option<u64> {
        let elapsed = T::now().saturating_duration_since(self.since);
        elapsed.as_nanos().try_into().ok()
    }
}

impl WorkerProgress {
    /// A worker's progress on `T`'s monotonic clock.
    pub fn on<T: WorkerThreads + 'static>() -> Self {
        Self::with_clock(Arc::new(HostClock::<T> {
            since: T::now(),
            host: PhantomData,
        }))
    }
}

#[cfg(any(test, feature = "test-support"))]
#[path = "worker/tests/barrier.rs"]
pub mod barrier;
#[cfg(any(test, feature = "test-support"))]
#[path = "worker/tests/threads.rs"]
pub mod test_threads;
