//! The Discipline window's form: a draft of the rules wanted, edited as the
//! trader types, and sent whole by [`RulesForm::save`], as `trade.lock.set`.
//!
//! The draft keeps each number as typed, so a half-typed value is never
//! rewritten under the cursor; it is read, and refused in words, only when
//! the trader saves.

use super::change::{Change, NOT_SAVED, SAVE_UNREAD};
use crate::error::ModelError;
use quantick_control_handlers::built_in::TRADING_LOCK;
use quantick_paper::plugin_api::settings::Row;
use quantick_paper::trading_lock::{
    LockHandle, LockMode, LockRule, LockRules, LossBasis, Preset, RULE_FIELDS,
};
use std::collections::BTreeMap;

const DAY_NEGATIVE: &str = "cutoff.when_day_negative";
const LAST_LOST: &str = "cutoff.when_last_trade_lost";

/// The rules with a switch.
const SWITCHES: [LockRule; 6] = [
    LockRule::DailyLoss,
    LockRule::AutoFlatten,
    LockRule::MaxSize,
    LockRule::Stop,
    LockRule::Pause,
    LockRule::Cutoff,
];

/// One rule as the window lays it out: its switch and the plugin's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    pub rule: LockRule,
    pub enabled: bool,
    pub row: &'static Row,
}

/// What the window and the banner of the rules file keep between frames.
#[derive(Default)]
pub struct LockWindow {
    /// The draft, while the window is up.
    pub form: Option<RulesForm>,
    /// Why the last Restore was refused.
    pub restore_refused: Option<String>,
}

/// The window's draft. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesForm {
    draft: LockRules,
    /// Lock now was pressed: the window runs `trade.lock.lock_now` as the
    /// trader's hand, then clears it.
    pub lock_now: bool,
    /// The draft was edited: the window drops what it said of an earlier
    /// refusal, then clears it.
    pub edited: bool,
    /// Each of [`RULE_FIELDS`]' numbers as typed, by key.
    texts: BTreeMap<&'static str, String>,
    /// Why the last save was refused, until the next edit.
    pub error: Option<String>,
}

impl RulesForm {
    /// A draft of the rules `lock` wants: the next session's, or while the
    /// rules file does not read the last rules that did, so a Save left as
    /// it opens keeps them.
    #[must_use]
    pub fn open(lock: &LockHandle) -> Self {
        Self::new(
            &lock
                .restorable()
                .unwrap_or_else(|| lock.report().wanted().clone()),
        )
    }

    /// A draft of `wanted`.
    #[must_use]
    pub fn new(wanted: &LockRules) -> Self {
        Self {
            texts: RULE_FIELDS
                .iter()
                .map(|field| (field.key, field.text(wanted)))
                .collect(),
            draft: wanted.clone(),
            error: None,
            lock_now: false,
            edited: false,
        }
    }

    /// Replace the rules with `preset`'s, keeping the mode and the assets' own.
    pub fn apply(&mut self, preset: Preset) {
        // The assets' own rule sets are not the preset's to change.
        let assets = std::mem::take(&mut self.draft.assets);
        *self = Self::new(&LockRules {
            assets,
            ..preset.rules(self.draft.mode)
        });
        self.touched();
    }

    /// The preset the draft is, `None` for a custom set (or a number that
    /// does not read yet).
    #[must_use]
    pub fn preset(&self) -> Option<Preset> {
        self.rules().ok().as_ref().and_then(Preset::of)
    }

    /// The rules, in the plugin's order and words.
    #[must_use]
    pub fn rows(&self) -> Vec<RuleRow> {
        (TRADING_LOCK.settings.iter())
            .filter_map(|row| {
                let rule = *(SWITCHES.iter()).find(|rule| rule.id() == row.switch)?;
                let enabled = self.draft.is_on(rule);
                Some(RuleRow { rule, enabled, row })
            })
            .collect()
    }

    /// Switch `rule` on or off.
    pub fn set_enabled(&mut self, rule: LockRule, on: bool) {
        *self.draft.switch_mut(rule) = on;
        self.touched();
    }

    /// The trader edited the draft: an earlier refusal is past. The setters
    /// call it; a widget editing a text or a flag in place calls it itself.
    pub fn touched(&mut self) {
        self.error = None;
        self.edited = true;
    }

    /// The text of the number keyed `key` in [`RULE_FIELDS`], for the
    /// window to edit in place. A key the table lacks edits a text no save
    /// reads.
    pub fn text_mut(&mut self, key: &'static str) -> &mut String {
        self.texts.entry(key).or_default()
    }

    /// The cutoff condition keyed `key` ([`Part::Flag`]); `None` for another.
    pub fn flag_mut(&mut self, key: &str) -> Option<&mut bool> {
        let cutoff = &mut self.draft.cutoff;
        match key {
            DAY_NEGATIVE => Some(&mut cutoff.when_day_negative),
            LAST_LOST => Some(&mut cutoff.when_last_trade_lost),
            _ => None,
        }
    }

    #[must_use]
    pub fn basis(&self) -> LossBasis {
        self.draft.daily_loss.basis
    }

    pub fn set_basis(&mut self, basis: LossBasis) {
        self.draft.daily_loss.basis = basis;
        self.touched();
    }

    #[must_use]
    pub fn mode(&self) -> LockMode {
        self.draft.mode
    }

    pub fn set_mode(&mut self, mode: LockMode) {
        self.draft.mode = mode;
        self.touched();
    }

    /// The draft as rules, every number read.
    ///
    /// # Errors
    ///
    /// The first number that does not read, named.
    pub fn rules(&self) -> Result<LockRules, ModelError> {
        let mut rules = self.draft.clone();
        for field in &RULE_FIELDS {
            let typed = self.texts.get(field.key).map_or("", String::as_str);
            field
                .read(&mut rules, typed)
                .map_err(|error| ModelError::invalid(error.to_string()))?;
        }
        Ok(rules)
    }

    /// Send the draft's rules once through `send`; `true` when they were
    /// taken, else [`Self::error`] says why. A refusal leaves the draft as
    /// typed; an answer that did not read replaces it with the rules `lock`
    /// holds.
    pub fn save(
        &mut self,
        lock: &LockHandle,
        send: impl FnOnce(LockRules) -> Result<(), ModelError>,
    ) -> bool {
        let rules = match self.rules() {
            Ok(rules) => rules,
            Err(error) => {
                self.error = Some(error.to_string());
                return false;
            }
        };
        match Change::of(lock, || send(rules)) {
            Change::Done => return true,
            Change::Refused(why) => self.error = Some(format!("{NOT_SAVED}: {why}")),
            Change::Unread => {
                *self = Self::open(lock);
                self.error = Some(SAVE_UNREAD.to_owned());
            }
        }
        false
    }
}
