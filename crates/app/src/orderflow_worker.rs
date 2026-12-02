//! The book worker, on this window's threads and clock; the runtime is
//! `quantick_orderflow::book_worker`'s.

pub(crate) use quantick_orderflow::book_worker::{BookCommand, BookWorker};

/// Spawn the book thread for `symbol`.
#[must_use]
pub(crate) fn spawn(symbol: &str) -> BookWorker {
    use crate::worker_progress::{OsThreads, WorkerProgress};
    BookWorker::start::<OsThreads>(symbol, WorkerProgress::on::<OsThreads>())
}
