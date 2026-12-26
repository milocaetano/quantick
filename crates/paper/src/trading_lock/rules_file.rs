//! Whether the trader's rules file read, putting back the last rules that
//! did, and what the disk refused to keep ([`NotSaved`]).
//!
//! Contract: a rules file that is there but does not read leaves every rule
//! off (from the next session when a saved day already stands under its
//! own), so no order waits on rules nobody can see - and the lock says so
//! ([`LockRulesState::Unreadable`], in every [`super::LockReport`]) until
//! the trader replaces the file. A missing file is no rules, said nowhere.
//! [`super::store`] keeps a copy of the last rules that read; restoring it
//! ([`TradingLock::restore_last_good`]) puts the trader's own rules back,
//! today's too unless that loosens them, so an agent may ask for it. Any
//! set replaces the broken file, which the store keeps aside first.

use crate::error::PaperError;
use schemars::JsonSchema;
use serde::Serialize;

use super::{LockRules, TradingLock};
use crate::route::Actor;

/// Whether the trader's rules file read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LockRulesState {
    /// The rules are the file's, or all off when there is no file.
    #[default]
    Read,
    /// The file is there but does not read: every rule is off, except the
    /// rules a day saved before it broke still stands under, until the
    /// trader restores the last rules that read
    /// (`trade.lock.restore_last_good`) or saves new ones.
    Unreadable {
        /// The rules file.
        path: String,
        /// Why it does not read, on one line.
        reason: String,
        /// A copy of the last rules that read is kept to restore.
        last_good: bool,
    },
}

// Written again with the next change, at the next set of the rules, even the
// same ones, and at exit. The docs below are published in `trade.lock.set`'s
// descriptor, which is near its size limit.
/// In use but not on disk: each names its file and the error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[schemars(inline)]
pub struct NotSaved {
    /// A restart brings the old rules back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    /// A restart forgets today's unsaved losses and locks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day: Option<String>,
}

impl NotSaved {
    pub(super) fn any(&self) -> bool {
        self.rules.is_some() || self.day.is_some()
    }

    pub(super) fn none(&self) -> bool {
        !self.any()
    }
}

impl TradingLock {
    /// Whether the trader's rules file read.
    #[must_use]
    pub fn rules_file(&self) -> &LockRulesState {
        &self.rules_file
    }

    /// The rules file at `path` did not read for `reason`; `last_good` are
    /// the last rules that did, when a copy is kept.
    pub(super) fn unreadable(
        &mut self,
        path: String,
        reason: String,
        last_good: Option<LockRules>,
    ) {
        self.rules_file = LockRulesState::Unreadable {
            path,
            reason,
            last_good: last_good.is_some(),
        };
        self.last_good = last_good;
    }

    /// The last rules that read, while the file does not and a copy is
    /// kept: what a rules form opens on, so saving it unchanged keeps them.
    #[must_use]
    pub fn restorable(&self) -> Option<&LockRules> {
        (self.rules_file != LockRulesState::Read)
            .then_some(self.last_good.as_ref())
            .flatten()
    }

    /// The file at `path` still does not read: replacing it failed for
    /// `reason`. The next set tries again.
    pub(super) fn unreadable_still(&mut self, path: String, reason: String) {
        let last_good = self.last_good.take();
        self.unreadable(path, reason, last_good);
    }

    /// The next save writes again what the disk refused.
    pub(super) fn retry_not_saved(&mut self) {
        self.changed |= self.not_saved.day.is_some();
        self.rules_changed |= self.not_saved.rules.is_some();
    }

    /// [`Self::retry_not_saved`] when that save writes something anyway.
    pub(super) fn retry_with_changes(&mut self) {
        if self.changed || self.rules_changed {
            self.retry_not_saved();
        }
    }

    /// Any set replaces a file that did not read, even with the rules it
    /// fell back to: whether this set does.
    pub(super) fn replaces_unreadable(&mut self) -> bool {
        std::mem::take(&mut self.rules_file) != LockRulesState::Read
    }

    /// Put back the last rules that read, as `actor` sets them. They were
    /// off by accident, not by an edit, so they are today's too, unless a
    /// position is open (rules that tighten under it wait, as any edit's
    /// do) or that loosens today's rules (a day the store kept from before
    /// the file broke).
    ///
    /// # Errors
    ///
    /// The file reads, no copy is kept, or [`Self::set_rules_by`] refuses;
    /// nothing changed.
    pub fn restore_last_good(&mut self, actor: Actor) -> Result<(), PaperError> {
        if self.rules_file == LockRulesState::Read {
            return Err(PaperError::refused(
                "the rules file reads - there is nothing to restore",
            ));
        }
        let Some(rules) = self.last_good.clone() else {
            return Err(PaperError::refused(
                "no copy of the last rules that read is kept",
            ));
        };
        self.set_rules_by(rules.clone(), actor)?;
        if self.open.is_empty()
            && let Some(day) = self.day.as_mut()
            && day.rules != rules
            && !rules.loosens(&day.rules)
        {
            day.rules = rules;
            self.changed = true;
        }
        Ok(())
    }
}
