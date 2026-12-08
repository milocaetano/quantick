//! The banner while the trader's rules file does not read: every rule is
//! off (from the next session when a saved day still stands under its own),
//! and the window must say so until he puts the lock back. What it says and
//! which actions it offers come from the lock's read
//! ([`LockRulesState::Unreadable`]); the app paints them.

use quantick_paper::trading_lock::{LockHandle, LockReport, LockRulesState};

/// The banner's headline while every rule is off.
pub const TITLE: &str = "Trading lock is OFF — the rules file could not be read.";
/// The headline while a day saved before the file broke still stands under
/// its rules.
pub const TITLE_TODAY: &str =
    "Trading lock rules file could not be read — today's rules still stand.";
/// The action that puts back the last rules that read.
pub const RESTORE: &str = "Restore last rules";
/// The action that opens the Discipline window.
pub const SETTINGS: &str = "Open lock settings";

/// What the banner says, while one stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableBanner {
    /// [`TITLE`] or [`TITLE_TODAY`], then on its own line the file, why it
    /// does not read, and what that leaves.
    pub text: String,
    /// Offer [`RESTORE`]: a copy of the last rules that read is kept.
    pub restore: bool,
}

impl UnreadableBanner {
    /// The banner `lock` calls for, reading its whole report only while one
    /// stands.
    #[must_use]
    pub fn read(lock: &LockHandle) -> Option<Self> {
        (lock.rules_file() != LockRulesState::Read)
            .then(|| Self::of(&lock.report()))
            .flatten()
    }

    /// The banner `report` calls for: `None` while the rules file reads or
    /// there is none.
    #[must_use]
    pub fn of(report: &LockReport) -> Option<Self> {
        let LockRulesState::Unreadable {
            path,
            reason,
            last_good,
        } = &report.rules_file
        else {
            return None;
        };
        let next = if *last_good {
            "restore your last rules or save new ones"
        } else {
            "save new rules"
        };
        let text = if report.rules.any_on() {
            format!(
                "{TITLE_TODAY}\n{path}: {reason}. \
                 From the next session every rule is off until you {next}."
            )
        } else {
            format!("{TITLE}\n{path}: {reason}. No order is blocked until you {next}.")
        };
        Some(Self {
            text,
            restore: *last_good,
        })
    }
}
