//! One document on its way to the disk beside the frame. The store that owns
//! the document holds this until the writer answers, so it knows what the file
//! will hold and every path that needs the file can wait for it.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

/// How a write ended: the document that is now the file, or nothing written.
pub type WriteAnswer<D> = Option<D>;

/// At most one write of a file at a time; empty when none is under way.
#[derive(Debug)]
pub struct PendingWrite<D>(Option<(Receiver<WriteAnswer<D>>, Instant)>);

impl<D> Default for PendingWrite<D> {
    fn default() -> Self {
        Self(None)
    }
}

impl<D> PendingWrite<D> {
    /// A write was handed over at `now` and answers on `answer`.
    pub fn begin(&mut self, answer: Receiver<WriteAnswer<D>>, now: Instant) {
        debug_assert!(self.0.is_none(), "one write of a file at a time");
        self.0 = Some((answer, now));
    }

    #[must_use]
    pub fn is_under_way(&self) -> bool {
        self.0.is_some()
    }

    /// The write's end, if it has ended. A writer that went away wrote nothing.
    pub fn poll(&mut self) -> Option<WriteAnswer<D>> {
        let answer = match self.0.as_ref()?.0.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        self.0 = None;
        Some(answer)
    }

    /// Wait for the write's end, with the time it was handed over.
    pub fn finish(&mut self) -> Option<(WriteAnswer<D>, Instant)> {
        let (answer, since) = self.0.take()?;
        Some((answer.recv().ok().flatten(), since))
    }
}
