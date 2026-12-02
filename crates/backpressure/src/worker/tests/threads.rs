//! The host a test runs workers on: plain threads and the monotonic clock,
//! which its progress reads too.

use super::{WorkerLife, WorkerThreads};
use crate::progress::WorkerProgress;
use std::sync::mpsc::{Receiver, RecvError, RecvTimeoutError};
use std::time::{Duration, Instant};

/// The window's idle wait: long enough that ordinary inter-frame packet
/// gaps are not idle.
pub const IDLE_WAIT: Duration = Duration::from_millis(250);

/// Plain named threads and the monotonic clock.
pub struct TestThreads;

impl WorkerThreads for TestThreads {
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

/// A worker's progress on the test host's clock.
pub fn monotonic() -> WorkerProgress {
    WorkerProgress::on::<TestThreads>()
}
