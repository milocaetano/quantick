//! The rules' numbers in one table, [`RULE_FIELDS`]: each number's key,
//! label, unit, range, the rule whose switch it judges under, which way it
//! loosens, and its accessors on [`LockRules`].
//!
//! Contract: [`LockRules::validate`], [`LockRules::loosens`] and the rules
//! form (`quantick-ui-model`'s discipline form) read every number through
//! this table, so a new number is its field on the rule, one row here and
//! the rule logic that uses it (and, for the window, the key placed in a
//! rule's sentence). Table order is the order the form reads its texts in
//! and, within each range group, the order `validate` names a broken one.

use std::str::FromStr;

use rust_decimal::Decimal;

use super::{LockRule, LockRules, fmt};
use crate::error::PaperError;

/// The least a number may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Floor {
    AboveZero,
    Zero,
    One,
}

/// Which way a number lets more through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Looser {
    Larger,
    Smaller,
}

/// How a number is kept, and so how it is typed.
#[derive(Debug, Clone, Copy)]
enum Access {
    Decimal(fn(&LockRules) -> Decimal, fn(&mut LockRules, Decimal)),
    Count(fn(&LockRules) -> u32, fn(&mut LockRules, u32)),
}

/// One number of the rules. See the module docs.
#[derive(Debug, Clone, Copy)]
pub struct RuleField {
    /// Its path in the rules file, e.g. `daily_loss.limit_points`.
    pub key: &'static str,
    /// As the trader is told it.
    label: &'static str,
    unit: &'static str,
    floor: Floor,
    /// The key of a number this one may not pass.
    max: Option<&'static str>,
    /// While this rule is on today, a looser number loosens the rules.
    rule: LockRule,
    looser: Looser,
    access: Access,
}

/// Every number of the rules. See the module docs.
pub const RULE_FIELDS: [RuleField; 8] = [
    RuleField {
        key: "max_size.contracts",
        label: "max size",
        unit: "contracts",
        floor: Floor::AboveZero,
        max: None,
        rule: LockRule::MaxSize,
        looser: Looser::Larger,
        access: Access::Decimal(|r| r.max_size.contracts, |r, v| r.max_size.contracts = v),
    },
    RuleField {
        key: "daily_loss.limit_points",
        label: "day loss limit",
        unit: "pts",
        floor: Floor::AboveZero,
        max: None,
        rule: LockRule::DailyLoss,
        looser: Looser::Larger,
        access: Access::Decimal(
            |r| r.daily_loss.limit_points,
            |r, v| r.daily_loss.limit_points = v,
        ),
    },
    RuleField {
        key: "daily_loss.contract_margin_points",
        label: "contract margin",
        unit: "pts",
        floor: Floor::AboveZero,
        max: None,
        rule: LockRule::DailyLoss,
        looser: Looser::Smaller,
        access: Access::Decimal(
            |r| r.daily_loss.contract_margin_points,
            |r, v| r.daily_loss.contract_margin_points = v,
        ),
    },
    RuleField {
        key: "daily_loss.final_contract_points",
        label: "last contract margin",
        unit: "pts",
        floor: Floor::AboveZero,
        max: Some("daily_loss.contract_margin_points"),
        rule: LockRule::DailyLoss,
        looser: Looser::Smaller,
        access: Access::Decimal(
            |r| r.daily_loss.final_contract_points,
            |r, v| r.daily_loss.final_contract_points = v,
        ),
    },
    RuleField {
        key: "stop.max_points_per_contract",
        label: "stop distance",
        unit: "pts",
        floor: Floor::AboveZero,
        max: None,
        rule: LockRule::Stop,
        looser: Looser::Larger,
        access: Access::Decimal(
            |r| r.stop.max_points_per_contract,
            |r, v| r.stop.max_points_per_contract = v,
        ),
    },
    RuleField {
        key: "auto_flatten.overshoot_points",
        label: "auto-flatten overshoot",
        unit: "pts",
        floor: Floor::Zero,
        max: None,
        // The stop budget's slack, flattening on or off.
        rule: LockRule::DailyLoss,
        looser: Looser::Larger,
        access: Access::Decimal(
            |r| r.auto_flatten.overshoot_points,
            |r, v| r.auto_flatten.overshoot_points = v,
        ),
    },
    RuleField {
        key: "pause.after_losses",
        label: "losses before a pause",
        unit: "",
        floor: Floor::One,
        max: None,
        rule: LockRule::Pause,
        looser: Looser::Larger,
        access: Access::Count(|r| r.pause.after_losses, |r, v| r.pause.after_losses = v),
    },
    RuleField {
        key: "pause.minutes",
        label: "pause minutes",
        unit: "",
        floor: Floor::One,
        max: None,
        rule: LockRule::Pause,
        looser: Looser::Smaller,
        access: Access::Count(|r| r.pause.minutes, |r, v| r.pause.minutes = v),
    },
];

impl RuleField {
    /// The row keyed `key`.
    #[must_use]
    pub fn of(key: &str) -> Option<&'static Self> {
        RULE_FIELDS.iter().find(|field| field.key == key)
    }

    fn value(&self, rules: &LockRules) -> Decimal {
        match self.access {
            Access::Decimal(get, _) => get(rules),
            Access::Count(get, _) => Decimal::from(get(rules)),
        }
    }

    /// The number in `rules` as the trader types it.
    #[must_use]
    pub fn text(&self, rules: &LockRules) -> String {
        match self.access {
            Access::Decimal(get, _) => get(rules).normalize().to_string(),
            Access::Count(get, _) => get(rules).to_string(),
        }
    }

    /// Read `typed` into `rules`.
    ///
    /// # Errors
    ///
    /// It does not read as this number's kind, in the trader's words.
    pub fn read(&self, rules: &mut LockRules, typed: &str) -> Result<(), PaperError> {
        let (label, typed) = (self.label, typed.trim());
        match self.access {
            Access::Decimal(_, set) => Decimal::from_str(typed)
                .map(|value| set(rules, value))
                .map_err(|_| {
                    PaperError::invalid(format!("the {label} is not a number: '{typed}'"))
                }),
            Access::Count(_, set) => typed.parse().map(|value| set(rules, value)).map_err(|_| {
                PaperError::invalid(format!("the {label} must be a whole number: '{typed}'"))
            }),
        }
    }

    fn check_floor(&self, rules: &LockRules) -> Result<(), PaperError> {
        let (label, unit, value) = (self.label, self.unit, self.value(rules));
        let broken = match self.floor {
            Floor::AboveZero => (value <= Decimal::ZERO)
                .then(|| format!("the {label} must be above 0 {unit}, not {}", fmt(value))),
            Floor::Zero => (value < Decimal::ZERO)
                .then(|| format!("the {label} must be 0 {unit} or more, not {}", fmt(value))),
            Floor::One => (value < Decimal::ONE).then(|| format!("the {label} must be at least 1")),
        };
        broken.map_or(Ok(()), |reason| Err(PaperError::invalid(reason)))
    }

    fn check_max(&self, rules: &LockRules) -> Result<(), PaperError> {
        let Some(bound) = self.max.and_then(Self::of) else {
            return Ok(());
        };
        let (value, most) = (self.value(rules), bound.value(rules));
        if value <= most {
            return Ok(());
        }
        Err(PaperError::invalid(format!(
            "the {} must be at most the {} of {} {}, not {}",
            self.label,
            bound.label,
            fmt(most),
            bound.unit,
            fmt(value),
        )))
    }

    /// Whether `rules` hold this number looser than `today` does.
    fn loosened(&self, rules: &LockRules, today: &LockRules) -> bool {
        let (now, was) = (self.value(rules), self.value(today));
        match self.looser {
            Looser::Larger => now > was,
            Looser::Smaller => now < was,
        }
    }
}

impl LockRules {
    /// Whether `rule`'s switch is on. The stop budget is the day limit's own.
    #[must_use]
    pub const fn is_on(&self, rule: LockRule) -> bool {
        match rule {
            LockRule::MaxSize => self.max_size.enabled,
            LockRule::DailyLoss | LockRule::StopBudget => self.daily_loss.enabled,
            LockRule::Pause => self.pause.enabled,
            LockRule::Stop => self.stop.enabled,
            LockRule::AutoFlatten => self.auto_flatten.enabled,
        }
    }

    /// `rule`'s switch. The stop budget is the day limit's own.
    pub fn switch_mut(&mut self, rule: LockRule) -> &mut bool {
        match rule {
            LockRule::MaxSize => &mut self.max_size.enabled,
            LockRule::DailyLoss | LockRule::StopBudget => &mut self.daily_loss.enabled,
            LockRule::Pause => &mut self.pause.enabled,
            LockRule::Stop => &mut self.stop.enabled,
            LockRule::AutoFlatten => &mut self.auto_flatten.enabled,
        }
    }

    /// Whether any number of a rule on `today` lets more through here.
    pub(super) fn loosens_a_number(&self, today: &Self) -> bool {
        RULE_FIELDS
            .iter()
            .any(|field| today.is_on(field.rule) && field.loosened(self, today))
    }

    /// Why these rules cannot be kept, in the trader's words: every number
    /// must be above zero, whether its rule is on or off, so switching one
    /// on never wakes a rule that judges nothing; the overshoot may be zero;
    /// the last contract's margin is at most a contract's.
    ///
    /// # Errors
    ///
    /// The first number out of its range, named: those that must be above
    /// zero, then a number past another, then the rest - the order the
    /// trader has always been told them in.
    pub fn validate(&self) -> Result<(), PaperError> {
        let above_zero = |want| {
            RULE_FIELDS
                .iter()
                .filter(move |field| (field.floor == Floor::AboveZero) == want)
        };
        for field in above_zero(true) {
            field.check_floor(self)?;
        }
        for field in &RULE_FIELDS {
            field.check_max(self)?;
        }
        for field in above_zero(false) {
            field.check_floor(self)?;
        }
        Ok(())
    }
}
