//! The book worker, on the feed host's threads and clock; the runtime is
//! `quantick_orderflow::book_worker`'s.

use quantick_orderflow::book_worker::BookWorker;

/// Spawn the book thread for `symbol`.
#[must_use]
pub fn spawn(symbol: &str) -> BookWorker {
    BookWorker::start_live::<quantick_feed::worker_threads::OsThreads>(symbol)
}
