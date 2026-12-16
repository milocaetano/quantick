//! The book worker, on this window's threads and clock; the runtime is
//! `quantick_orderflow::book_worker`'s.

#[cfg(test)]
pub(crate) use quantick_orderflow::book_worker::BookCommand;
pub(crate) use quantick_orderflow::book_worker::BookWorker;

/// Spawn the book thread for `symbol`.
#[must_use]
pub(crate) fn spawn(symbol: &str) -> BookWorker {
    use quantick_feed::worker_threads::{OsThreads, WorkerProgress};
    BookWorker::start::<OsThreads>(symbol, WorkerProgress::on::<OsThreads>())
}
