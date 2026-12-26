//! A change of the trading lock's rules by hand, and whether it landed.
//!
//! The lock itself says so: it is read before and after the change is sent,
//! so an answer that got lost is never taken for a refusal, and nothing is
//! sent twice.

use crate::error::ModelError;
use quantick_paper::trading_lock::LockHandle;

/// What the window says before the reason of a refused Save.
pub const NOT_SAVED: &str = "Nothing was saved";
/// What the banner says before the reason of a refused Restore.
pub const NOT_RESTORED: &str = "Nothing was restored";
/// What the form says over the rules read back after an unread answer.
pub const SAVE_UNREAD: &str = "The app's answer could not be read. These are the rules now saved.";
/// What the toast says when Restore landed and its answer did not read.
pub const RESTORE_UNREAD: &str =
    "The app's answer could not be read, but your last rules are saved again.";

/// How a change sent to the lock went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Done,
    /// Nothing changed, and why.
    Refused(ModelError),
    /// An error came back, yet the lock changed.
    Unread,
}

impl Change {
    /// Run `send` once and read from `lock` whether it changed anything.
    pub fn of(lock: &LockHandle, send: impl FnOnce() -> Result<(), ModelError>) -> Self {
        let before = lock.report();
        match send() {
            Ok(()) => Self::Done,
            Err(_) if lock.report() != before => Self::Unread,
            Err(why) => Self::Refused(why),
        }
    }
}
