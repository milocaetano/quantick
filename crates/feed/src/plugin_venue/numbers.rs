//! The request numbers of one plugin: which were used is known after a restart.
//!
//! **Contract:** the file holds a number no request is above. It is raised, a minute
//! of milliseconds at a time, before a request above it goes out. When that fails
//! the request goes out all the same, because it may be a flatten, but
//! [`Numbers::has_failed`] holds entries back and no session starts until storing
//! works again. After a clock set back a number may repeat if storing had failed until
//! the app ended, or if the file was deleted or restored. Two data folders do not know
//! of each other's numbers at all.
//!
//! The lock beside the file is held for as long as an execution process of the plugin
//! is known to run, so there is one session at a time, whichever copy of the
//! app over the same data folder asks.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use quantick_workspace::{durable_file, write_refusal};
use serde_json::{Value, json};
use tracing::warn;

const VERSION: u64 = 1;
/// How far above the number in use the stored one is set.
const AHEAD: u64 = 60_000;
/// How long a failed write waits for the next try.
const RETRY_MS: i64 = 2_000;

#[derive(Debug, thiserror::Error)]
pub enum NumbersRefused {
    #[error("another session of this plugin still runs, here or in another copy of the app")]
    InUse,
    #[error("the last request number in '{}' cannot be read, and none may be used twice", .0.display())]
    Unreadable(PathBuf),
    #[error("the last request number cannot be stored in '{}': {source}", .file.display())]
    NotStored { file: PathBuf, source: io::Error },
}

pub(super) struct Numbers {
    file: PathBuf,
    lock: Arc<File>,
    /// What the file holds.
    pub(super) stored: u64,
    /// The highest number asked for.
    needs: u64,
    failed: bool,
    tried_ms: i64,
}

impl Numbers {
    /// Lock and read `file`. One that does not exist is of a first run.
    pub(super) fn open(file: PathBuf) -> Result<Self, NumbersRefused> {
        let lock = match lock_beside(&file) {
            Ok(lock) => lock.ok_or(NumbersRefused::InUse)?,
            Err(source) => return Err(NumbersRefused::NotStored { file, source }),
        };
        let stored = match fs::read(&file) {
            Ok(bytes) => number_in(&bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(0),
            Err(_) => None,
        };
        let Some(stored) = stored else {
            return Err(NumbersRefused::Unreadable(file));
        };
        Ok(Self {
            file,
            lock: Arc::new(lock),
            stored,
            needs: stored.saturating_add(1),
            failed: false,
            tried_ms: 0,
        })
    }

    /// Held for as long as a session may run.
    pub(super) fn lock(&self) -> Arc<File> {
        Arc::clone(&self.lock)
    }

    pub(super) fn has_failed(&self) -> bool {
        self.failed
    }

    /// Make sure that a session may start now: storing works.
    pub(super) fn settle(&mut self, now_ms: i64) -> Result<(), NumbersRefused> {
        self.needs = self.needs.max(u64::try_from(now_ms).unwrap_or(0));
        if self.failed || self.needs > self.stored {
            self.store(now_ms)?;
        }
        Ok(())
    }

    /// `request` is about to go out.
    pub(super) fn cover(&mut self, request: u64, now_ms: i64) {
        self.needs = self.needs.max(request);
        if self.needs > self.stored && !self.failed {
            let _ = self.store(now_ms);
        }
    }

    /// Raise the stored number well before a request needs it, and try again now and
    /// then what failed.
    pub(super) fn keep_ahead(&mut self, now_ms: i64) {
        let next = self.needs.max(u64::try_from(now_ms).unwrap_or(0));
        let near = next.saturating_add(AHEAD / 2) > self.stored;
        let waited = !(0..RETRY_MS).contains(&now_ms.saturating_sub(self.tried_ms));
        if (self.failed || near) && waited {
            self.needs = next;
            let _ = self.store(now_ms);
        }
    }

    fn store(&mut self, now_ms: i64) -> Result<(), NumbersRefused> {
        self.tried_ms = now_ms;
        let last = self.needs.saturating_add(AHEAD);
        let text = json!({"version": VERSION, "last_request": last}).to_string();
        let done = durable_file::replace(&self.file, text);
        let failed_before = std::mem::replace(&mut self.failed, done.is_err());
        done.map_err(|source| {
            if !failed_before {
                warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PLUGIN_REQUEST_NUMBER_NOT_STORED",
                    path = %self.file.display(),
                    error = %source,
                    action = "entries_blocked",
                    "the last request number could not be stored"
                );
            }
            NumbersRefused::NotStored {
                file: self.file.clone(),
                source,
            }
        })?;
        self.stored = last;
        Ok(())
    }
}

/// The locked file beside `file`, or `None` while another holds it.
fn lock_beside(file: &Path) -> io::Result<Option<File>> {
    write_refusal::guard_write(file).map_err(io::Error::other)?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    let lock = options.open(file.with_extension("lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// One past the range of a time leaves no room to count on from, so it is no number.
fn number_in(bytes: &[u8]) -> Option<u64> {
    let said: Value = serde_json::from_slice(bytes).ok()?;
    let last = said["last_request"].as_u64()?;
    (said["version"] == VERSION && i64::try_from(last).is_ok()).then_some(last)
}

#[cfg(test)]
#[path = "numbers_tests.rs"]
mod tests;
