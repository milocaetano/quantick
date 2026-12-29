//! The banner while the trader's rules file does not read, and while a lock that
//! should be on cannot answer, so no entry goes. What it says and
//! which actions it offers come from the lock's read
//! ([`LockRulesState::Unreadable`]); the app paints them. It also stands
//! while the disk refuses the rules or the day ([`NotSaved`]): a restart
//! would lose them, and the window that saved the rules has closed; and
//! while the saved day did not read, or its two files differ; and while a
//! section's symbol belongs to a family now; and, after a restart, for the rest
//! of a day whose lock's close was not confirmed.

use quantick_paper::trading_lock::{LockHandle, LockReport, LockRulesState, NotSaved};

/// The banner's headline while every rule is off.
pub const TITLE: &str = "Trading lock is OFF — the rules file could not be read.";
/// The headline while a day saved before the file broke still stands under
/// its rules.
pub const TITLE_TODAY: &str =
    "Trading lock rules file could not be read — today's rules still stand.";
/// The headline while entries wait for the lock's answer.
pub const NO_ENTRIES: &str = "Trading lock cannot answer — no new entries.";
/// The headline while the rules in use are not in their file.
pub const RULES_NOT_SAVED: &str =
    "Trading lock rules are in use but not saved to disk — a restart would lose them.";
/// The same for rules that wait for the next session.
pub const NEXT_RULES_NOT_SAVED: &str =
    "Trading lock rules for tomorrow are not saved to disk — a restart would lose them.";
/// The headline while the day is not in its file.
pub const DAY_NOT_SAVED: &str = "Today's losses and locks are not saved to disk — a restart could forget them and let entries through.";
/// The headline while the saved day did not read.
pub const DAY_UNREAD: &str = "Today's losses and locks may be missing — the file that keeps them could not be read, so entries the lock would refuse could go through.";
/// The headline while the day's two files do not say the same, one that does
/// not read included.
pub const DAY_DISAGREES: &str = "The two files that keep today's losses and locks do not say the same — the stricter answer stands until tomorrow.";
/// The headline while a close from before a restart was not confirmed.
pub const CLOSE_UNCONFIRMED: &str =
    "Trading lock: a close was due and not confirmed — check your position.";
/// The headline while a section judges nothing of the family that holds its symbol.
pub const SECTION_MOVED: &str = "Trading lock rules written for an old asset name do not apply.";
/// Where such a section is changed.
pub const SECTION_EDIT: &str =
    "Change it in trading-lock.toml while Quantick is closed, or with trade.lock.set.";
/// When a refused write is tried again.
pub const TRIED_AGAIN: &str = "Quantick tries again when you press Save in the lock settings, at the lock's next change, and when it closes.";
/// The action that puts back the last rules that read.
pub const RESTORE: &str = "Restore last rules";
/// The action that opens the Discipline window.
pub const SETTINGS: &str = "Open lock settings";

/// What the banner says, while one stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadableBanner {
    /// Each headline that holds, then on its own line the file, what is
    /// wrong with it, and what that leaves.
    pub text: String,
    /// Offer [`RESTORE`]: a copy of the last rules that read is kept.
    pub restore: bool,
}

impl UnreadableBanner {
    /// The banner `lock` calls for, reading its whole report only while one
    /// stands.
    #[must_use]
    pub fn read(lock: &LockHandle) -> Option<Self> {
        lock.files_fault()
            .then(|| Self::of(&lock.report()))
            .flatten()
    }

    /// The banner `report` calls for: `None` while the rules file reads or
    /// there is none, the saved day did and its files agree, the disk
    /// took every write, and every section applies.
    #[must_use]
    pub fn of(report: &LockReport) -> Option<Self> {
        let mut parts = Vec::new();
        if let Some(why) = report.no_answer {
            let sentence = why.of_entry().sentence;
            let sentence = sentence.strip_prefix("your").unwrap_or(&sentence);
            parts.push(format!("{NO_ENTRIES}\nYour{sentence}."));
        }
        if !report.unconfirmed_closes.is_empty() {
            parts.push(CLOSE_UNCONFIRMED.to_owned());
            parts.extend((report.unconfirmed_closes.iter()).map(|close| format!("{close}.")));
        }
        let (unreadable, restore) = unreadable(report).unzip();
        parts.extend(unreadable);
        if let Some(why) = &report.day_unread {
            parts.push(if report.no_answer.is_some() {
                format!("{why}.")
            } else {
                format!("{DAY_UNREAD}\n{why}.")
            });
        }
        if let Some(why) = &report.day_disagreement {
            parts.push(format!("{DAY_DISAGREES}\n{why}."));
        }
        let NotSaved { rules, day } = &report.not_saved;
        if let Some(why) = rules {
            let title = match report.next_rules {
                None => RULES_NOT_SAVED,
                Some(_) => NEXT_RULES_NOT_SAVED,
            };
            parts.push(format!("{title}\n{why}."));
        }
        if let Some(why) = day {
            parts.push(format!("{DAY_NOT_SAVED}\n{why}."));
        }
        if rules.is_some() || day.is_some() {
            parts.push(TRIED_AGAIN.to_owned());
        }
        if !report.moved_sections.is_empty() {
            parts.push(SECTION_MOVED.to_owned());
            parts.extend((report.moved_sections.iter()).map(|moved| format!("{}.", moved.why)));
            parts.push(SECTION_EDIT.to_owned());
        }
        (!parts.is_empty()).then(|| Self {
            text: parts.join("\n"),
            restore: restore.unwrap_or(false),
        })
    }
}

/// What a rules file that does not read says, and whether the last rules
/// that did can be put back.
fn unreadable(report: &LockReport) -> Option<(String, bool)> {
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
    let text = if report.no_answer.is_some() {
        format!("{path}: {reason}.")
    } else if report.rules.any_on() {
        format!(
            "{TITLE_TODAY}\n{path}: {reason}. \
             From tomorrow every rule is off until you {next}."
        )
    } else {
        format!("{TITLE}\n{path}: {reason}. No order is blocked until you {next}.")
    };
    Some((text, *last_good))
}
