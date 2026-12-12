//! The trader's edit of the lock's rules, and the presets offered for it.
//!
//! Contract: an edit replaces the rules *wanted*. While today is quiet (no
//! close on any route, no fired auto-flatten, no losing run;
//! [`super::LockDay::quiet`]) and no account holds a position, today's
//! rules become them at once, at the edit, and after the app loads the day
//! at the first time told with every account's seat told flat: with
//! nothing done and nothing open there is no loss to escape. While a
//! position is held, and from the day's first activity, today's rules stay
//! frozen
//! ([`super::TradingLock::tell`] starts the next session date with the
//! rules wanted then), so loosening never unlocks today and tightening
//! waits for the next date too. Before the host first told a date there is
//! no day in force, and the first day starts with the rules wanted. The
//! report names which it was ([`super::EditTakesEffect`]). The host saves
//! the edited rules once ([`super::TradingLock::take_rules_changed`],
//! [`super::store`]).
//! Who may edit is the caller's gate: the `trade.lock.set` call asks for
//! the trader's grant. An agent holding it may tighten today, but a set
//! that loosens today's rules ([`LockRules::loosens`]) waits for the next
//! session date even on a quiet day ([`super::TradingLock::set_rules_by`]).

use crate::error::PaperError;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    FlattenRule, LockMode, LockRules, LossBasis, LossRule, PauseRule, SizeRule, StopRule, fmt,
};

/// A named set of the four rules. The mode is the trader's own choice and
/// no preset changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Every rule off: the lock as shipped.
    Off,
    /// The day's loss limit alone.
    Light,
    /// The trader's approved profile: 2 contracts, 1000 pts net a day
    /// sizing each entry at 250 pts a contract (a last one while 100 are
    /// left), flattened past it by 100, a 10 min pause after 2 losing
    /// positions, a stop within 500 pts.
    Standard,
    /// Standard, tighter: 600 pts a day and a 30 min pause.
    Strict,
}

/// The Light and Standard daily limit, in points times contracts.
const DAY_LIMIT_POINTS: i64 = 1000;
/// The Strict daily limit.
const STRICT_DAY_LIMIT_POINTS: i64 = 600;
/// The Strict pause, in minutes.
const STRICT_PAUSE_MINUTES: u32 = 30;

impl Preset {
    /// Every preset, in the order the window offers them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Light, Self::Standard, Self::Strict];

    /// The preset's name as the window shows it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Light => "Light",
            Self::Standard => "Standard",
            Self::Strict => "Strict",
        }
    }

    /// What the preset holds, in one line.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::Off => "every rule off",
            Self::Light => "day limit 1000 pts net only, flattened past it by 100",
            Self::Standard => {
                "max 2 contracts, day limit 1000 pts net at 250 pts a contract, flattened past \
                 it by 100, 10 min pause after 2 losses, stop within 500 pts"
            }
            Self::Strict => {
                "max 2 contracts, day limit 600 pts net at 250 pts a contract, flattened past \
                 it by 100, 30 min pause after 2 losses, stop within 500 pts"
            }
        }
    }

    /// The preset's rules, in `mode`.
    #[must_use]
    pub fn rules(self, mode: LockMode) -> LockRules {
        let standard = LockRules {
            mode,
            max_size: SizeRule {
                enabled: true,
                ..SizeRule::default()
            },
            daily_loss: LossRule {
                enabled: true,
                limit_points: Decimal::from(DAY_LIMIT_POINTS),
                basis: LossBasis::Net,
                ..LossRule::default()
            },
            pause: PauseRule {
                enabled: true,
                ..PauseRule::default()
            },
            stop: StopRule {
                enabled: true,
                ..StopRule::default()
            },
            auto_flatten: FlattenRule::default(),
        };
        match self {
            Self::Off => LockRules {
                mode,
                ..LockRules::default()
            },
            Self::Light => LockRules {
                mode,
                daily_loss: standard.daily_loss,
                ..LockRules::default()
            },
            Self::Standard => standard,
            Self::Strict => LockRules {
                daily_loss: LossRule {
                    limit_points: Decimal::from(STRICT_DAY_LIMIT_POINTS),
                    ..standard.daily_loss
                },
                pause: PauseRule {
                    minutes: STRICT_PAUSE_MINUTES,
                    ..standard.pause
                },
                ..standard
            },
        }
    }

    /// The preset `rules` are, mode aside; `None` is a custom set.
    #[must_use]
    pub fn of(rules: &LockRules) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|preset| preset.rules(rules.mode) == *rules)
    }
}

impl LockRules {
    /// Whether any of the four rules is on.
    #[must_use]
    pub const fn any_on(&self) -> bool {
        self.max_size.enabled || self.daily_loss.enabled || self.pause.enabled || self.stop.enabled
    }

    /// Whether these rules relax any rule `today` has on: the mode to
    /// warn, a rule off, or a number that lets more through - a larger
    /// size or limit, a smaller contract margin, a later or shorter pause, a
    /// wider stop or overshoot, or a loss basis that may count less than
    /// today's (net to gross or peak, and peak to gross, count at least as
    /// much). A rule off today relaxes nothing.
    #[must_use]
    pub fn loosens(&self, today: &Self) -> bool {
        let (size, was_size) = (&self.max_size, &today.max_size);
        let (loss, was_loss) = (&self.daily_loss, &today.daily_loss);
        let (pause, was_pause) = (&self.pause, &today.pause);
        let (stop, was_stop) = (&self.stop, &today.stop);
        let flatten = |rules: &Self| rules.daily_loss.enabled && rules.auto_flatten.enabled;
        // Gross counts at least what peak does, and both what net does.
        let counts_less = match (was_loss.basis, loss.basis) {
            (was, now) if was == now => false,
            (LossBasis::Net, _) | (LossBasis::Peak, LossBasis::Gross) => false,
            _ => true,
        };
        (self.mode == LockMode::Warn && today.mode == LockMode::Refuse)
            || (was_size.enabled && (!size.enabled || size.contracts > was_size.contracts))
            || (was_loss.enabled
                && (!loss.enabled
                    || loss.limit_points > was_loss.limit_points
                    || counts_less
                    || loss.contract_margin_points < was_loss.contract_margin_points
                    || loss.final_contract_points < was_loss.final_contract_points
                    // The stop budget's slack, flattening on or off.
                    || self.auto_flatten.overshoot_points > today.auto_flatten.overshoot_points))
            || (flatten(today) && !flatten(self))
            || (was_pause.enabled
                && (!pause.enabled
                    || pause.after_losses > was_pause.after_losses
                    || pause.minutes < was_pause.minutes))
            || (was_stop.enabled
                && (!stop.enabled
                    || stop.max_points_per_contract > was_stop.max_points_per_contract))
    }

    /// Why these rules cannot be kept, in the trader's words: every number
    /// must be above zero, whether its rule is on or off, so switching one
    /// on never wakes a rule that judges nothing; the overshoot may be zero;
    /// the last contract's margin is at most a contract's.
    ///
    /// # Errors
    ///
    /// The first number out of its range, named.
    pub fn validate(&self) -> Result<(), PaperError> {
        let loss = &self.daily_loss;
        let positive = [
            ("max size", self.max_size.contracts, "contracts"),
            ("day loss limit", loss.limit_points, "pts"),
            ("contract margin", loss.contract_margin_points, "pts"),
            ("last contract margin", loss.final_contract_points, "pts"),
            ("stop distance", self.stop.max_points_per_contract, "pts"),
        ];
        for (what, value, unit) in positive {
            if value <= Decimal::ZERO {
                return Err(PaperError::invalid(format!(
                    "the {what} must be above 0 {unit}, not {}",
                    fmt(value)
                )));
            }
        }
        if loss.final_contract_points > loss.contract_margin_points {
            return Err(PaperError::invalid(format!(
                "the last contract margin must be at most the contract margin of {} pts, not {}",
                fmt(loss.contract_margin_points),
                fmt(loss.final_contract_points),
            )));
        }
        let overshoot = self.auto_flatten.overshoot_points;
        if overshoot < Decimal::ZERO {
            return Err(PaperError::invalid(format!(
                "the auto-flatten overshoot must be 0 pts or more, not {}",
                fmt(overshoot)
            )));
        }
        let counts = [
            ("losses before a pause", self.pause.after_losses),
            ("pause minutes", self.pause.minutes),
        ];
        for (what, value) in counts {
            if value == 0 {
                return Err(PaperError::invalid(format!(
                    "the {what} must be at least 1"
                )));
            }
        }
        Ok(())
    }
}
