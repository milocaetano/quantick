//! The Discipline window's rules form (`form.rs`), and the banner while the
//! rules file does not read (`unreadable.rs`).
//!
//! Presentation only. Every decision is `quantick_paper::trading_lock`'s. The
//! words of the rules, the top bar's lamp and its day card are
//! `plugins/trading-lock`'s.

use quantick_paper::trading_lock::{LockMode, LossBasis};

mod change;
mod form;
pub mod unreadable;

#[cfg(test)]
pub(crate) mod tests;

pub use change::{Change, NOT_RESTORED, NOT_SAVED, RESTORE_UNREAD, SAVE_UNREAD};
pub use form::{LockWindow, RuleRow, RulesForm};
pub use quantick_paper::plugin_api::settings::Part;
pub use unreadable::UnreadableBanner;

/// The Discipline window's footer.
pub const FOOTER: &str = "Changes apply now while you are flat and before the day's first trade; otherwise tomorrow. Loosening a rule cannot unlock today. The day ends at midnight in the app's time zone.";
/// The routes the lock judges; the window shows them, and no switch turns
/// one off.
pub const ROUTES_NOTE: &str = "The lock judges SIM, DEMO and REAL alike.";
/// The trader's own lock in the Discipline window.
pub const LOCK_NOW: &str = "Lock now";
/// What it does, on hover.
pub const LOCK_NOW_HOVER: &str = "No more entries on this chart's route and asset until tomorrow; \
     closes still go. It cannot be undone today.";
/// The two modes, in the window's words.
pub const MODES: [(LockMode, &str); 2] = [
    (LockMode::Refuse, "refuse the order"),
    (LockMode::Warn, "warn only"),
];
/// The three ways the daily loss is counted, in the window's order.
pub const BASES: [LossBasis; 3] = [LossBasis::Net, LossBasis::Gross, LossBasis::Peak];
