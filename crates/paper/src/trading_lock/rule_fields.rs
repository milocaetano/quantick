//! The rules' numbers in one table, [`RULE_FIELDS`]. Contract:
//! [`LockRules::validate`], [`LockRules::loosens`] and the rules form
//! (`quantick-ui-model`'s discipline form) read every number through it, so a
//! new number is its field on the rule, one row here and the rule logic that
//! uses it (and, for the window, its key in a rule's sentence).

use std::cmp::Ordering;
use std::str::FromStr;

use rust_decimal::Decimal;

use super::{ClockTime, LockRule, LockRules, fmt};
use crate::error::PaperError;

/// The most a number in [`SUMMED`] may be, so the day's sums and the marks
/// they place, at a 1e-8 size on a 1e-8 tick, stay within a `Decimal`.
const MOST_POINTS: Decimal = Decimal::from_parts(3_567_587_328, 232, 0, false, 0);
/// The numbers the lock adds up with a day's result.
const SUMMED: [&str; 2] = ["daily_loss.limit_points", "auto_flatten.overshoot_points"];

/// The least a number may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Floor {
    AboveZero,
    Zero,
    One,
}

/// How a number is kept, and so how it is typed.
#[derive(Debug, Clone, Copy)]
enum Access {
    Decimal(fn(&LockRules) -> Decimal, fn(&mut LockRules, Decimal)),
    Count(fn(&LockRules) -> u32, fn(&mut LockRules, u32)),
    /// A time of day, compared as minutes since midnight.
    Clock(fn(&LockRules) -> ClockTime, fn(&mut LockRules, ClockTime)),
}

/// One number of the rules. See the module docs.
#[derive(Debug, Clone, Copy)]
pub struct RuleField {
    /// Its path in the rules file, e.g. `daily_loss.limit_points`.
    pub key: &'static str,
    /// As the trader is told it.
    pub label: &'static str,
    /// Empty for a count and a time.
    pub unit: &'static str,
    floor: Floor,
    /// The key of a number this one may not pass.
    max: Option<&'static str>,
    /// While this rule is on today, a looser number loosens the rules.
    rule: LockRule,
    /// `Greater` when a larger number lets more through, `Less` a smaller.
    looser: Ordering,
    access: Access,
}

/// One row: `rule.number`, label, unit, floor, gating rule, looser way,
/// kind and the key of the number it may not pass.
macro_rules! row {
    ($r:ident.$n:ident, $label:literal, $unit:literal, $floor:ident, $rule:ident, $looser:ident, $kind:ident, $max:expr) => {
        RuleField {
            key: concat!(stringify!($r), ".", stringify!($n)),
            label: $label,
            unit: $unit,
            floor: Floor::$floor,
            max: $max,
            rule: LockRule::$rule,
            looser: Ordering::$looser,
            access: Access::$kind(|rules| rules.$r.$n, |rules, value| rules.$r.$n = value),
        }
    };
}

/// Every number of the rules. See the module docs.
#[rustfmt::skip]
pub const RULE_FIELDS: [RuleField; 9] = [
    row!(max_size.contracts, "max size", "contracts", AboveZero, MaxSize, Greater, Decimal, None),
    row!(daily_loss.limit_points, "day loss limit", "pts", AboveZero, DailyLoss, Greater, Decimal, None),
    row!(daily_loss.contract_margin_points, "contract margin", "pts", AboveZero, DailyLoss, Less, Decimal, None),
    row!(daily_loss.final_contract_points, "last contract margin", "pts", AboveZero, DailyLoss, Less, Decimal,
        Some("daily_loss.contract_margin_points")),
    row!(stop.max_points_per_contract, "stop distance", "pts", AboveZero, Stop, Greater, Decimal, None),
    // The stop budget's slack, flattening on or off.
    row!(auto_flatten.overshoot_points, "auto-flatten overshoot", "pts", Zero, DailyLoss, Greater, Decimal, None),
    row!(pause.after_losses, "losses before a pause", "", One, Pause, Greater, Count, None),
    row!(pause.minutes, "pause minutes", "", One, Pause, Less, Count, None),
    row!(cutoff.at, "cutoff time", "", Zero, Cutoff, Greater, Clock, None),
];

impl RuleField {
    fn value(&self, rules: &LockRules) -> Decimal {
        match self.access {
            Access::Decimal(get, _) => get(rules),
            Access::Count(get, _) => Decimal::from(get(rules)),
            Access::Clock(get, _) => Decimal::from(get(rules).minutes()),
        }
    }

    /// The number in `rules` as the trader types it.
    #[must_use]
    pub fn text(&self, rules: &LockRules) -> String {
        match self.access {
            Access::Clock(get, _) => get(rules).to_string(),
            _ => plain(self.value(rules)),
        }
    }

    /// Read `typed` into `rules`.
    ///
    /// # Errors
    ///
    /// It does not read as this number's kind, or it carries a mark that
    /// could mean another number, in the trader's words.
    pub fn read(&self, rules: &mut LockRules, typed: &str) -> Result<(), PaperError> {
        let (label, typed) = (self.label, typed.trim());
        let meant = match self.access {
            Access::Clock(..) => Vec::new(),
            _ => readings(typed),
        };
        if !meant.is_empty() {
            let meant: Vec<_> = meant.into_iter().map(plain).collect();
            let meant = meant.join(" or ");
            return Err(PaperError::invalid(format!(
                "the {label} '{typed}' could mean {meant} - type it plainly, as {meant}"
            )));
        }
        let read = match self.access {
            Access::Decimal(_, set) => Decimal::from_str(typed)
                .map(|value| set(rules, value))
                .map_err(|_| "is not a number"),
            Access::Count(_, set) => typed
                .parse()
                .map(|value| set(rules, value))
                .map_err(|_| "must be a whole number"),
            Access::Clock(_, set) => typed
                .parse()
                .map(|value| set(rules, value))
                .map_err(|_| "must be a time like 12:00"),
        };
        read.map_err(|kind| PaperError::invalid(format!("the {label} {kind}: '{typed}'")))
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
        let bound = RULE_FIELDS.iter().find(|field| Some(field.key) == self.max);
        let Some(bound) = bound else { return Ok(()) };
        let (value, most) = (self.value(rules), bound.value(rules));
        if value <= most {
            return Ok(());
        }
        let (label, of, unit) = (self.label, bound.label, bound.unit);
        Err(PaperError::invalid(format!(
            "the {label} must be at most the {of} of {} {unit}, not {}",
            fmt(most),
            fmt(value),
        )))
    }

    /// Whether the lock cannot add this number up with a day's result.
    fn too_large(&self, rules: &LockRules) -> bool {
        SUMMED.contains(&self.key) && self.value(rules).abs() > MOST_POINTS
    }

    fn check_sum(&self, rules: &LockRules) -> Result<(), PaperError> {
        if !self.too_large(rules) {
            return Ok(());
        }
        Err(PaperError::invalid(format!(
            "the {} must be at most {} {}, not {}",
            self.label,
            fmt(MOST_POINTS),
            self.unit,
            fmt(self.value(rules)),
        )))
    }
}

/// What `typed` could mean, when a thousands mark or a decimal comma leaves
/// that open; empty for a plain number and for no number at all.
fn readings(typed: &str) -> Vec<Decimal> {
    let digits = typed.strip_prefix(['+', '-']).unwrap_or(typed);
    let sign = if typed.starts_with('-') { "-" } else { "" };
    let Some(last) = digits.rfind(['.', ',']) else {
        return Vec::new();
    };
    let (whole, fraction) = (&digits[..last], &digits[last + 1..]);
    let (mark, other) = match digits[last..].starts_with('.') {
        true => ('.', ','),
        false => (',', '.'),
    };
    let number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    // "1.000" and "12,500,000" are grouped by thousands; "0.500" is not.
    let grouped = |text: &str, mark: char| {
        text.split_once(mark).is_some_and(|(first, rest)| {
            number(first)
                && first.len() <= 3
                && !first.starts_with('0')
                && rest.split(mark).all(|part| number(part) && part.len() == 3)
        })
    };
    let thousands = grouped(digits, mark).then(|| digits.replace(mark, ""));
    if thousands.is_none() && mark == '.' && !whole.contains(other) {
        return Vec::new();
    }
    let decimal = (number(fraction) && (number(whole) || grouped(whole, other)))
        .then(|| format!("{}.{fraction}", whole.replace(other, "")));
    [thousands, decimal]
        .into_iter()
        .flatten()
        .filter_map(|text| Decimal::from_str(&format!("{sign}{text}")).ok())
        .collect()
}

/// `value` as [`RuleField::read`] takes it back: a fourth decimal keeps
/// 1.125 from reading as 1125.
fn plain(value: Decimal) -> String {
    let text = value.normalize().to_string();
    if readings(&text).is_empty() {
        text
    } else {
        format!("{text}0")
    }
}

impl LockRules {
    /// Whether `rule`'s switch is on. The stop budget is the day limit's own.
    #[must_use]
    pub fn is_on(&self, rule: LockRule) -> bool {
        *self.clone().switch_mut(rule)
    }

    /// `rule`'s switch. The stop budget is the day limit's own.
    pub fn switch_mut(&mut self, rule: LockRule) -> &mut bool {
        match rule {
            LockRule::MaxSize => &mut self.max_size.enabled,
            LockRule::DailyLoss | LockRule::StopBudget => &mut self.daily_loss.enabled,
            LockRule::Pause => &mut self.pause.enabled,
            LockRule::Stop => &mut self.stop.enabled,
            LockRule::AutoFlatten => &mut self.auto_flatten.enabled,
            LockRule::Cutoff => &mut self.cutoff.enabled,
            // The trader's lock has no switch: the rules' own stands in.
            LockRule::Manual => &mut self.enabled,
        }
    }

    /// Whether any number of a rule on `today` lets more through here.
    pub(super) fn loosens_a_number(&self, today: &Self) -> bool {
        RULE_FIELDS.iter().any(|field| {
            today.is_on(field.rule) && field.value(self).cmp(&field.value(today)) == field.looser
        })
    }

    /// Take each number of a rule on `other` that this lets more through by,
    /// or whose rule is off here.
    pub(super) fn take_tighter_numbers(&mut self, other: &Self) {
        let own = self.clone();
        for field in &RULE_FIELDS {
            let looser = field.value(&own).cmp(&field.value(other)) == field.looser;
            if other.is_on(field.rule) && (looser || !own.is_on(field.rule)) {
                match field.access {
                    Access::Decimal(get, set) => set(self, get(other)),
                    Access::Count(get, set) => set(self, get(other)),
                    Access::Clock(get, set) => set(self, get(other)),
                }
            }
        }
    }

    /// Put the shipped number in the place of each one, an asset's included,
    /// that the lock cannot compute with; whether there was any.
    pub(super) fn replace_too_large(&mut self) -> bool {
        let shipped = Self::default();
        let mut replaced = false;
        for field in &RULE_FIELDS {
            if let Access::Decimal(get, set) = field.access
                && field.too_large(self)
            {
                set(self, get(&shipped));
                replaced = true;
            }
        }
        for rules in self.assets.values_mut() {
            replaced |= rules.replace_too_large();
        }
        replaced
    }

    /// Why these rules cannot be kept, in the trader's words: each number
    /// within its row's range whether its rule is on or off, so switching one
    /// on never wakes a rule that judges nothing.
    ///
    /// # Errors
    ///
    /// The first number out of range: those above zero, then one past
    /// another, then the rest - the order the trader was always told in.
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
            field.check_sum(self)?;
        }
        for field in above_zero(false) {
            field.check_floor(self)?;
        }
        for (asset, rules) in &self.assets {
            if asset.trim().is_empty() || asset.contains(':') || !rules.assets.is_empty() {
                return Err(PaperError::invalid(format!(
                    "assets.{asset}: an asset is named, without ':', and holds no assets of its own"
                )));
            }
            rules.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "rule_fields_tests.rs"]
mod rule_fields_tests;
