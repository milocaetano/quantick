//! The banner while the trader's rules file does not read: every rule is
//! off and no order is blocked, and the window must say so until he puts
//! the lock back. What it says and which actions it offers come from the
//! lock's read ([`LockRulesState::Unreadable`]); the app paints them.

use quantick_paper::trading_lock::{LockReport, LockRulesState};

/// The banner's headline.
pub const TITLE: &str = "Trading lock is OFF — the rules file could not be read.";
/// The action that puts back the last rules that read.
pub const RESTORE: &str = "Restore last rules";
/// The action that opens the Discipline window.
pub const SETTINGS: &str = "Open lock settings";

/// What the banner says, while one stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableBanner {
    /// [`TITLE`], then on its own line the file, why it does not read, and
    /// what that leaves.
    pub text: String,
    /// Offer [`RESTORE`]: a copy of the last rules that read is kept.
    pub restore: bool,
}

impl UnreadableBanner {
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
        Some(Self {
            text: format!("{TITLE}\n{path}: {reason}. No order is blocked until you {next}."),
            restore: *last_good,
        })
    }
}
