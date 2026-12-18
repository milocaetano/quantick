//! The Discipline window's form: a draft of the rules wanted, edited as the
//! trader types, and saved whole through the lock's one edit,
//! [`LockHandle::set_rules`] - the command `trade.lock.set` runs too.
//!
//! The draft keeps each number as typed, so a half-typed value is never
//! rewritten under the cursor; it is read, and refused in words, only when
//! the trader saves.

use crate::error::ModelError;
use quantick_paper::trading_lock::{
    LockHandle, LockMode, LockRule, LockRules, LossBasis, Preset, RULE_FIELDS,
};
use std::collections::BTreeMap;

const DAY_NEGATIVE: &str = "cutoff.when_day_negative";
const LAST_LOST: &str = "cutoff.when_last_trade_lost";

/// A piece of a rule's sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Words(&'static str),
    /// The number keyed so in the lock's [`RULE_FIELDS`].
    Number(&'static str),
    /// The loss basis picker.
    Basis,
    /// A condition's switch keyed so in [`RulesForm::flag_mut`], and its words.
    Flag(&'static str, &'static str),
}

/// One rule as the window lays it out: its switch, its sentence and a hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    pub rule: LockRule,
    pub enabled: bool,
    pub parts: &'static [Part],
    pub hint: &'static str,
}

/// The window's draft. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesForm {
    draft: LockRules,
    /// Lock now was pressed: the window sends `TradeCommand::LockNow` to
    /// the active chart, then clears it.
    pub lock_now: bool,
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
    }

    /// The preset the draft is, `None` for a custom set (or a number that
    /// does not read yet).
    #[must_use]
    pub fn preset(&self) -> Option<Preset> {
        self.rules().ok().as_ref().and_then(Preset::of)
    }

    /// The rules, in the window's order.
    #[must_use]
    pub fn rows(&self) -> [RuleRow; 6] {
        use Part::{Basis, Flag, Number, Words};
        let rules = &self.draft;
        [
            RuleRow {
                rule: LockRule::DailyLoss,
                enabled: rules.is_on(LockRule::DailyLoss),
                parts: &[
                    Words("Lock the day at a loss of"),
                    Number("daily_loss.limit_points"),
                    Words("pts, counted as"),
                    Basis,
                    Words("- size each entry at"),
                    Number("daily_loss.contract_margin_points"),
                    Words("pts a contract, a last one while"),
                    Number("daily_loss.final_contract_points"),
                    Words("pts are left"),
                ],
                hint: "Points times contracts, open positions included. An entry over the size \
                       left is trimmed to it; a stop that would lose more than is left, \
                       overshoot included, is refused. Entries stop until the next session.",
            },
            RuleRow {
                rule: LockRule::AutoFlatten,
                enabled: rules.is_on(LockRule::AutoFlatten),
                parts: &[
                    Words(
                        "Flatten everything once the day, open positions included, passes the limit by",
                    ),
                    Number("auto_flatten.overshoot_points"),
                    Words("pts"),
                ],
                hint: "Needs the day loss limit on. Fires once per session date on SIM, DEMO \
                       and REAL; the day stays locked. Warn mode only says so.",
            },
            RuleRow {
                rule: LockRule::MaxSize,
                enabled: rules.is_on(LockRule::MaxSize),
                parts: &[
                    Words("Hold at most"),
                    Number("max_size.contracts"),
                    Words("contracts"),
                ],
                hint: "Open, working and in-flight orders count. A larger order is trimmed \
                       to fit; a close is never cut.",
            },
            RuleRow {
                rule: LockRule::Stop,
                enabled: rules.is_on(LockRule::Stop),
                parts: &[
                    Words("Every entry carries a stop, at most"),
                    Number("stop.max_points_per_contract"),
                    Words("pts per contract away"),
                ],
                hint: "An entry without a stop is refused.",
            },
            RuleRow {
                rule: LockRule::Pause,
                enabled: rules.is_on(LockRule::Pause),
                parts: &[
                    Words("After"),
                    Number("pause.after_losses"),
                    Words("losing positions in a row, pause entries for"),
                    Number("pause.minutes"),
                    Words("min"),
                ],
                hint: "Reversals wait too. Closing, reducing and cancelling never wait.",
            },
            RuleRow {
                rule: LockRule::Cutoff,
                enabled: rules.is_on(LockRule::Cutoff),
                parts: &[
                    Words("From"),
                    Number("cutoff.at"),
                    Words("no entries while"),
                    Flag(DAY_NEGATIVE, "the day is negative"),
                    Flag(LAST_LOST, "or the last position lost"),
                ],
                hint: "Local time. Once it trips, entries stop until the next session, \
                       whatever closes later; closing and reducing never wait.",
            },
        ]
    }

    /// Switch `rule` on or off.
    pub fn set_enabled(&mut self, rule: LockRule, on: bool) {
        *self.draft.switch_mut(rule) = on;
        self.error = None;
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
    }

    #[must_use]
    pub fn mode(&self) -> LockMode {
        self.draft.mode
    }

    pub fn set_mode(&mut self, mode: LockMode) {
        self.draft.mode = mode;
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

    /// Save the draft through the lock's edit; `true` once it is kept, else
    /// [`Self::error`] says why.
    pub fn save(&mut self, lock: &LockHandle) -> bool {
        let saved = self.rules().and_then(|rules| {
            lock.set_rules(rules)
                .map_err(|error| ModelError::invalid(error.to_string()))
        });
        self.error = saved.err().map(|error| error.to_string());
        self.error.is_none()
    }
}
