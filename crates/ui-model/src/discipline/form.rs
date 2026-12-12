//! The Discipline window's form: a draft of the rules wanted, edited as the
//! trader types, and saved whole through the lock's one edit,
//! [`LockHandle::set_rules`] - the command `trade.lock.set` runs too.
//!
//! The draft keeps each number as typed, so a half-typed value is never
//! rewritten under the cursor; it is read, and refused in words, only when
//! the trader saves.

use crate::error::ModelError;
use std::str::FromStr;

use quantick_paper::trading_lock::{LockHandle, LockMode, LockRule, LockRules, LossBasis, Preset};
use rust_decimal::Decimal;

/// A number the trader types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Contracts,
    DayLimit,
    StopPoints,
    AfterLosses,
    PauseMinutes,
    ContractMargin,
    FinalContract,
    Overshoot,
}

const FIELDS: [Field; 8] = [
    Field::Contracts,
    Field::DayLimit,
    Field::StopPoints,
    Field::AfterLosses,
    Field::PauseMinutes,
    Field::ContractMargin,
    Field::FinalContract,
    Field::Overshoot,
];

/// A piece of a rule's sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Words(&'static str),
    Number(Field),
    /// The loss basis picker.
    Basis,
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
    texts: [String; 8],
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
            texts: FIELDS.map(|field| text(wanted, field)),
            draft: wanted.clone(),
            error: None,
        }
    }

    /// Replace the rules with `preset`'s, keeping the mode.
    pub fn apply(&mut self, preset: Preset) {
        *self = Self::new(&preset.rules(self.draft.mode));
    }

    /// The preset the draft is, `None` for a custom set (or a number that
    /// does not read yet).
    #[must_use]
    pub fn preset(&self) -> Option<Preset> {
        self.rules().ok().as_ref().and_then(Preset::of)
    }

    /// The rules, in the window's order.
    #[must_use]
    pub fn rows(&self) -> [RuleRow; 5] {
        use Part::{Basis, Number, Words};
        let rules = &self.draft;
        [
            RuleRow {
                rule: LockRule::DailyLoss,
                enabled: rules.daily_loss.enabled,
                parts: &[
                    Words("Lock the day at a loss of"),
                    Number(Field::DayLimit),
                    Words("pts, counted as"),
                    Basis,
                    Words("- size each entry at"),
                    Number(Field::ContractMargin),
                    Words("pts a contract, a last one while"),
                    Number(Field::FinalContract),
                    Words("pts are left"),
                ],
                hint: "Points times contracts, open positions included. An entry over the size \
                       left is trimmed to it; a stop that would lose more than is left, \
                       overshoot included, is refused. Entries stop until the next session.",
            },
            RuleRow {
                rule: LockRule::AutoFlatten,
                enabled: rules.auto_flatten.enabled,
                parts: &[
                    Words(
                        "Flatten everything once the day, open positions included, passes the limit by",
                    ),
                    Number(Field::Overshoot),
                    Words("pts"),
                ],
                hint: "Needs the day loss limit on. Fires once per session date on SIM, DEMO \
                       and REAL; the day stays locked. Warn mode only says so.",
            },
            RuleRow {
                rule: LockRule::MaxSize,
                enabled: rules.max_size.enabled,
                parts: &[
                    Words("Hold at most"),
                    Number(Field::Contracts),
                    Words("contracts"),
                ],
                hint: "Open, working and in-flight orders count. A larger order is trimmed \
                       to fit; a close is never cut.",
            },
            RuleRow {
                rule: LockRule::Stop,
                enabled: rules.stop.enabled,
                parts: &[
                    Words("Every entry carries a stop, at most"),
                    Number(Field::StopPoints),
                    Words("pts per contract away"),
                ],
                hint: "An entry without a stop is refused.",
            },
            RuleRow {
                rule: LockRule::Pause,
                enabled: rules.pause.enabled,
                parts: &[
                    Words("After"),
                    Number(Field::AfterLosses),
                    Words("losing positions in a row, pause entries for"),
                    Number(Field::PauseMinutes),
                    Words("min"),
                ],
                hint: "Reversals wait too. Closing, reducing and cancelling never wait.",
            },
        ]
    }

    /// Switch `rule` on or off.
    pub fn set_enabled(&mut self, rule: LockRule, on: bool) {
        let rules = &mut self.draft;
        *match rule {
            LockRule::MaxSize => &mut rules.max_size.enabled,
            // The stop budget is the day limit's own: it has no switch.
            LockRule::DailyLoss | LockRule::StopBudget => &mut rules.daily_loss.enabled,
            LockRule::Pause => &mut rules.pause.enabled,
            LockRule::Stop => &mut rules.stop.enabled,
            LockRule::AutoFlatten => &mut rules.auto_flatten.enabled,
        } = on;
        self.error = None;
    }

    /// The text of `field`, for the window to edit in place.
    pub fn text_mut(&mut self, field: Field) -> &mut String {
        &mut self.texts[index(field)]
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
        rules.max_size.contracts = decimal(self, Field::Contracts, "max size")?;
        rules.daily_loss.limit_points = decimal(self, Field::DayLimit, "day loss limit")?;
        rules.stop.max_points_per_contract = decimal(self, Field::StopPoints, "stop distance")?;
        rules.pause.after_losses = count(self, Field::AfterLosses, "losses before a pause")?;
        rules.pause.minutes = count(self, Field::PauseMinutes, "pause minutes")?;
        rules.daily_loss.contract_margin_points =
            decimal(self, Field::ContractMargin, "contract margin")?;
        rules.daily_loss.final_contract_points =
            decimal(self, Field::FinalContract, "last contract margin")?;
        rules.auto_flatten.overshoot_points =
            decimal(self, Field::Overshoot, "auto-flatten overshoot")?;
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

const fn index(field: Field) -> usize {
    match field {
        Field::Contracts => 0,
        Field::DayLimit => 1,
        Field::StopPoints => 2,
        Field::AfterLosses => 3,
        Field::PauseMinutes => 4,
        Field::ContractMargin => 5,
        Field::FinalContract => 6,
        Field::Overshoot => 7,
    }
}

fn text(rules: &LockRules, field: Field) -> String {
    match field {
        Field::Contracts => rules.max_size.contracts.normalize().to_string(),
        Field::DayLimit => rules.daily_loss.limit_points.normalize().to_string(),
        Field::StopPoints => rules.stop.max_points_per_contract.normalize().to_string(),
        Field::AfterLosses => rules.pause.after_losses.to_string(),
        Field::PauseMinutes => rules.pause.minutes.to_string(),
        Field::ContractMargin => rules
            .daily_loss
            .contract_margin_points
            .normalize()
            .to_string(),
        Field::FinalContract => rules
            .daily_loss
            .final_contract_points
            .normalize()
            .to_string(),
        Field::Overshoot => rules.auto_flatten.overshoot_points.normalize().to_string(),
    }
}

fn decimal(form: &RulesForm, field: Field, what: &str) -> Result<Decimal, ModelError> {
    let typed = form.texts[index(field)].trim();
    Decimal::from_str(typed)
        .map_err(|_| ModelError::invalid(format!("the {what} is not a number: '{typed}'")))
}

fn count(form: &RulesForm, field: Field, what: &str) -> Result<u32, ModelError> {
    let typed = form.texts[index(field)].trim();
    typed
        .parse()
        .map_err(|_| ModelError::invalid(format!("the {what} must be a whole number: '{typed}'")))
}
