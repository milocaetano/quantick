//! The worker's mailboxes: locks that survive a panicked holder.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Lock a mailbox, recovering the guard if a holder panicked.
///
/// Every mailbox here is replaced or cloned whole, so a panic on a holding
/// thread cannot leave one torn; recovering keeps a worker panic from
/// cascading into the UI thread, which reads these every frame.
pub(crate) fn recovered<T>(mailbox: &Mutex<T>) -> MutexGuard<'_, T> {
    mailbox.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[path = "mailbox_tests.rs"]
mod poison_tests;
