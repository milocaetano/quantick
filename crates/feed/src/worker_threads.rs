//! The threads and clock the window runs its workers on, behind
//! `quantick_backpressure::worker`'s port, and the progress diagnostics those
//! workers publish. This is the level of the graph that owns threads and the
//! clock, so the port's one real implementation lives here.

use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::time::{Duration, Instant};

pub use quantick_backpressure::progress::{ProgressSnapshot, WorkerProgress};
use quantick_backpressure::worker::{WorkerLife, WorkerThreads};

/// How long a worker holding unfinished output waits for more input before
/// publishing it: longer than ordinary inter-frame packet gaps.
const IDLE_WAIT: Duration = Duration::from_millis(250);

/// The window's worker threads: named OS threads and the monotonic clock
/// their timings and progress read.
pub struct OsThreads;
impl WorkerThreads for OsThreads {
    fn try_start(
        name: &'static str,
        body: Box<dyn FnOnce() + Send>,
    ) -> std::io::Result<Box<dyn WorkerLife>> {
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(body)?;
        Ok(Box::new(thread))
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
