//! The worker-thread port. A crate below `app` describes what its worker
//! does and when one starts; the host that may own threads and a clock
//! starts it and tells it the time.

use std::sync::mpsc::{Receiver, RecvError};
use std::thread::JoinHandle;
use std::time::Instant;

/// The host a worker runs on: the window in production, a test's own
/// threads under test.
pub trait WorkerThreads {
    /// Run `body` on a new thread named `name`.
    fn start(name: &'static str, body: Box<dyn FnOnce() + Send>) -> JoinHandle<()>;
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

#[cfg(any(test, feature = "test-support"))]
#[path = "worker/tests/barrier.rs"]
pub mod barrier;
#[cfg(any(test, feature = "test-support"))]
#[path = "worker/tests/threads.rs"]
pub mod test_threads;
