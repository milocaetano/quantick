//! Disk reads that run beside the frame, one at a time per reader, of which
//! only the last one asked for is wanted.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// A read holding all it needs, so any thread can run it.
pub trait Read: Send + Sync + 'static {
    type Found: Send + 'static;
    fn run(&self) -> Self::Found;
}

/// The read under way and the one asked for since.
pub struct LatestRead<R: Read> {
    under_way: Option<(Arc<R>, Receiver<R::Found>)>,
    next: Option<R>,
}

impl<R: Read> Default for LatestRead<R> {
    fn default() -> Self {
        Self {
            under_way: None,
            next: None,
        }
    }
}

impl<R: Read> LatestRead<R> {
    pub fn ask(&mut self, read: R) {
        self.next = Some(read);
        if self.under_way.is_none() {
            self.start_next();
        }
    }

    /// The read that will be shown: the last one asked for.
    pub fn wanted(&self) -> Option<&R> {
        let under_way = self.under_way.as_ref().map(|(read, _)| read.as_ref());
        self.next.as_ref().or(under_way)
    }

    fn start_next(&mut self) {
        let Some(read) = self.next.take().map(Arc::new) else {
            return;
        };
        let (sender, found) = channel();
        let beside = Arc::clone(&read);
        let work = move || {
            let _ = sender.send(beside.run());
        };
        // Refused, the sender is gone, and the next poll reads in place.
        if let Err(error) = crate::threads::spawn_detached("quantick-journal-read", work) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "JOURNAL_READ_IN_FRAME",
                %error,
                "no thread for a journal read; it runs in the frame"
            );
        }
        self.under_way = Some((read, found));
    }

    /// What was found, once it is there and nothing newer was asked for.
    pub fn poll(&mut self) -> Option<R::Found> {
        let (read, answer) = self.under_way.as_ref()?;
        let found = match answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            _ if self.next.is_some() => None,
            Ok(found) => Some(found),
            Err(TryRecvError::Disconnected) => Some(read.run()),
        };
        self.under_way = None;
        self.start_next();
        found
    }

    /// What the last read asked for finds, waited for.
    pub fn finish(&mut self) -> Option<R::Found> {
        let under_way = self.under_way.take();
        if let Some(read) = self.next.take() {
            return Some(read.run());
        }
        under_way.map(|(read, found)| found.recv().unwrap_or_else(|_| read.run()))
    }
}
