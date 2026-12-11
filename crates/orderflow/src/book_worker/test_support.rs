//! The book worker's test-side reach: its published book, a constructor on
//! a test's threads and its barrier, for this crate's tests and, under the
//! `test-support` feature, for the tests of a crate that drives it.

use super::{BookCommand, BookPublished, BookWorker, WorkerProgress};

impl BookWorker {
    pub fn published(&self) -> BookPublished {
        self.publication().book
    }

    /// The production consumer, unstarted, on a test's threads, so a fixture
    /// can finish its first ordinary send and sample before admission starts.
    pub fn prepared_for_test(
        symbol: &str,
        progress: WorkerProgress,
    ) -> (Self, impl FnOnce() + Send + 'static) {
        Self::prepared::<quantick_backpressure::worker::test_threads::TestThreads>(symbol, progress)
    }

    /// Block until every command sent before this call has been applied and
    /// published. A flush the worker never acknowledged is this call's
    /// failure, named here.
    #[allow(clippy::panic, reason = "test-side helper: an unacknowledged flush is the test's failure, named in the message")]
    pub fn flush(&self) {
        use quantick_backpressure::worker::barrier;
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        self.send(BookCommand::Flush(ack_tx));
        if let Err(why) = barrier::await_reply(&self.commands, &ack_rx) {
            panic!("{}", barrier::unacknowledged("book worker", why));
        }
    }
}
