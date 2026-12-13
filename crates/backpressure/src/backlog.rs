//! What happens to a worker command when its bounded queue is full.
//!
//! The UI thread never blocks on a worker and never drops a command. A
//! command the queue cannot take right now is parked on the owner's side, in
//! order, and offered again on the next send and on the next per-frame read.
//! While it waits, a newer command that supersedes the last parked one folds
//! into it — a forming-bar update carries its predecessor's unsent prints, a
//! layout request replaces the layout it obsoletes — so a burst the worker is
//! behind on is queued as work, never as a longer history of the same work.
//! Both events are counted; [`crate::progress`] publishes the counts.
//!
//! Which pairs fold is the command type's own knowledge, handed in as a plain
//! function: a payload with no superseding pairs uses [`never`], and the
//! buffer then only preserves order.

use std::collections::VecDeque;
use std::sync::mpsc::{SyncSender, TrySendError};

/// Whether `newer` supersedes `older`, the last command still parked.
///
/// Return `None` after folding `newer` into `older`; return `Some(newer)` when
/// both must reach the worker, in that order.
pub type Merge<T> = fn(older: &mut T, newer: T) -> Option<T>;

/// The policy for a payload with no superseding pairs: every command keeps
/// its place.
#[cfg(any(test, feature = "test-support"))]
pub fn never<T>(_older: &mut T, newer: T) -> Option<T> {
    Some(newer)
}

/// What became of one offered command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admitted {
    /// It is in the worker's queue.
    Queued,
    /// The queue was full; it waits here, behind everything parked before it.
    Parked,
    /// The queue was full; it folded into the last parked command.
    Merged,
}

/// The worker is gone. Nothing parked can ever be delivered, so the buffer
/// was emptied; `lost` is how many commands that discarded, and `sent` how
/// many had entered the channel before the disconnect was seen — accepted,
/// and to be counted as such.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disconnected {
    pub lost: usize,
    pub sent: usize,
}

/// The worker is gone and the offered command comes back to its owner,
/// together with the count of parked commands the disconnect discarded
/// (the returned command is not among them) and of those that entered the
/// channel before it was seen.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused<T> {
    pub command: T,
    pub lost: usize,
    pub sent: usize,
}

/// Commands accepted from the owner that the queue has not taken yet.
pub struct Parked<T> {
    commands: VecDeque<T>,
    merge: Merge<T>,
}

impl<T> Parked<T> {
    pub fn new(merge: Merge<T>) -> Self {
        Self {
            commands: VecDeque::new(),
            merge,
        }
    }

    /// How many commands are parked.
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Whether nothing is parked.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Offer `command` to the queue, behind anything already parked.
    ///
    /// Returns what became of it and how many earlier parked commands entered
    /// the queue on the way.
    pub fn offer(
        &mut self,
        sender: &SyncSender<T>,
        command: T,
    ) -> Result<(Admitted, usize), Refused<T>> {
        let drained = match self.drain(sender) {
            Ok(drained) => drained,
            Err(gone) => {
                return Err(Refused {
                    command,
                    lost: gone.lost,
                    sent: gone.sent,
                });
            }
        };
        if !self.commands.is_empty() {
            return Ok((self.park(command), drained));
        }
        match sender.try_send(command) {
            Ok(()) => Ok((Admitted::Queued, drained)),
            Err(TrySendError::Full(command)) => Ok((self.park(command), drained)),
            Err(TrySendError::Disconnected(command)) => Err(Refused {
                command,
                lost: 0,
                sent: drained,
            }),
        }
    }

    fn park(&mut self, command: T) -> Admitted {
        match self.commands.back_mut() {
            Some(older) => match (self.merge)(older, command) {
                None => Admitted::Merged,
                Some(command) => {
                    self.commands.push_back(command);
                    Admitted::Parked
                }
            },
            None => {
                self.commands.push_back(command);
                Admitted::Parked
            }
        }
    }

    /// Move parked commands into the queue, oldest first, until it is full or
    /// this buffer is empty. Returns how many entered.
    pub fn drain(&mut self, sender: &SyncSender<T>) -> Result<usize, Disconnected> {
        let mut sent = 0;
        while let Some(command) = self.commands.pop_front() {
            match sender.try_send(command) {
                Ok(()) => sent += 1,
                Err(TrySendError::Full(command)) => {
                    self.commands.push_front(command);
                    break;
                }
                Err(TrySendError::Disconnected(_)) => {
                    let lost = self.commands.len() + 1;
                    self.commands.clear();
                    return Err(Disconnected { lost, sent });
                }
            }
        }
        Ok(sent)
    }
}

#[cfg(test)]
#[path = "backlog_tests.rs"]
mod backlog_tests;
