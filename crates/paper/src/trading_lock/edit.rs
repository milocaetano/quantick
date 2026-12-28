//! The trader's edit of the lock's rules, and the presets offered for it.
//!
//! Contract: an edit replaces the rules *wanted*. While today is quiet (no
//! close on any route, no fired auto-flatten, no losing run;
//! [`crate::kept_day::KeptDay::quiet`]) and no account holds a position, today's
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

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{LockMode, LockRule, LockRules, LossBasis};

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

/// The rules with a switch of their own.
const SWITCHED: [LockRule; 5] = [
    LockRule::MaxSize,
    LockRule::DailyLoss,
    LockRule::Pause,
    LockRule::Stop,
    LockRule::Cutoff,
];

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

    /// The preset's rules, in `mode`: the shipped numbers, its rules on.
    #[must_use]
    pub fn rules(self, mode: LockMode) -> LockRules {
        use LockRule::{DailyLoss, MaxSize, Pause, Stop};
        let mut rules = LockRules {
            mode,
            ..LockRules::default()
        };
        let on: &[LockRule] = match self {
            Self::Off => &[],
            Self::Light => &[DailyLoss],
            Self::Standard | Self::Strict => &[MaxSize, DailyLoss, Pause, Stop],
        };
        for rule in on {
            *rules.switch_mut(*rule) = true;
            if *rule == DailyLoss {
                rules.daily_loss.limit_points = Decimal::from(DAY_LIMIT_POINTS);
                rules.daily_loss.basis = LossBasis::Net;
            }
        }
        if self == Self::Strict {
            rules.daily_loss.limit_points = Decimal::from(STRICT_DAY_LIMIT_POINTS);
            rules.pause.minutes = STRICT_PAUSE_MINUTES;
        }
        rules
    }

    /// The preset `rules` are, mode aside; `None` is a custom set.
    #[must_use]
    pub fn of(rules: &LockRules) -> Option<Self> {
        Self::ALL.into_iter().find(|preset| {
            let preset = preset.rules(rules.mode);
            LockRules {
                assets: rules.assets.clone(),
                ..preset
            } == *rules
        })
    }
}

/// The day in force as an edit of anything that judges its orders finds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditDay {
    /// `YYYY-MM-DD`; `None` until the host told a date in this run.
    pub date: Option<String>,
    /// Nothing traded or locked it yet and every account is known to be flat:
    /// an edit is today's, and not only the next session date's.
    pub takes_edits: bool,
}

impl super::LockHandle {
    /// The day as an edit made now finds it.
    #[must_use]
    pub fn edit_day(&self) -> EditDay {
        let lock = self.0.borrow();
        let day = lock.day.as_ref().filter(|_| lock.dated);
        let open = |day: &super::Today| {
            // Before an account has a seat nobody told of a position held.
            !lock.live.is_empty() && lock.quiet_now() && !day.kept.shut()
        };
        EditDay {
            date: day.map(|day| day.kept.session_date().to_owned()),
            takes_edits: day.is_some_and(open),
        }
    }
}

impl LockRules {
    /// Whether any of the rules is on, for any asset.
    #[must_use]
    pub fn any_on(&self) -> bool {
        (self.enabled
            && (self.max_size.enabled
                || self.daily_loss.enabled
                || self.pause.enabled
                || self.stop.enabled
                || self.cutoff.enabled))
            || self.assets.values().any(Self::any_on)
    }

    /// Whether these rules relax any rule `today` has on: the mode to
    /// warn, a rule off, or a number that lets more through - a larger
    /// size or limit, a smaller contract margin, a later or shorter pause, a
    /// wider stop or overshoot, a later cutoff or one of its conditions
    /// off, or a loss basis that may count less than
    /// today's (net to gross or peak, and peak to gross, count at least as
    /// much). A rule off today relaxes nothing. Each asset is weighed by
    /// the rules that judge it, its own section's or these; its mode as
    /// [`Self::mode_for`] reads it, rules off or on, since the mode also
    /// decides the risk per trade.
    #[must_use]
    pub fn loosens(&self, today: &Self) -> bool {
        let named = || (self.assets.keys()).chain(today.assets.keys());
        let warns = |asset: &str| {
            self.mode_for(asset) == LockMode::Warn && today.mode_for(asset) == LockMode::Refuse
        };
        warns("")
            || named().any(|asset| warns(asset))
            || self.for_asset("").loosens_alone(today.for_asset(""))
            || named().any(|asset| (self.for_asset(asset)).loosens_alone(today.for_asset(asset)))
    }

    /// These rules, each made as strict as `other`'s: looser than neither.
    #[must_use]
    pub(super) fn strictest(&self, other: &Self) -> Self {
        if !self.loosens(other) {
            return self.clone();
        }
        if !other.loosens(self) {
            return other.clone();
        }
        let of = |asset: &str| {
            let mut rules = (self.for_asset(asset)).strictest_alone(other.for_asset(asset));
            if self.mode_for(asset) != other.mode_for(asset) {
                rules.mode = LockMode::Refuse;
            } else {
                rules.mode = self.mode_for(asset);
            }
            rules
        };
        let mut rules = of("");
        rules.assets = (self.assets.keys().chain(other.assets.keys()))
            .map(|asset| (asset.clone(), of(asset)))
            .collect();
        rules
    }

    fn strictest_alone(&self, other: &Self) -> Self {
        let mut rules = self.clone();
        rules.assets.clear();
        rules.enabled |= other.enabled;
        rules.take_tighter_numbers(other);
        if other.daily_loss.enabled {
            let counts = |basis| match basis {
                LossBasis::Net => 0,
                LossBasis::Peak => 1,
                LossBasis::Gross => 2,
            };
            let (own, its) = (&self.daily_loss, other.daily_loss.basis);
            if !own.enabled || counts(its) > counts(own.basis) {
                rules.daily_loss.basis = its;
            }
            rules.auto_flatten.enabled =
                other.auto_flatten.enabled || (own.enabled && self.auto_flatten.enabled);
        }
        if other.cutoff.enabled {
            let own = self.cutoff.enabled;
            let (cut, its) = (&mut rules.cutoff, &other.cutoff);
            cut.when_day_negative = its.when_day_negative || (own && cut.when_day_negative);
            cut.when_last_trade_lost =
                its.when_last_trade_lost || (own && cut.when_last_trade_lost);
        }
        for rule in SWITCHED {
            *rules.switch_mut(rule) |= other.is_on(rule);
        }
        rules
    }

    fn loosens_alone(&self, today: &Self) -> bool {
        let flatten = |rules: &Self| rules.daily_loss.enabled && rules.auto_flatten.enabled;
        // Gross counts at least what peak does, and both what net does.
        let counts_less = match (today.daily_loss.basis, self.daily_loss.basis) {
            (was, now) if was == now => false,
            (LossBasis::Net, _) | (LossBasis::Peak, LossBasis::Gross) => false,
            _ => true,
        };
        let switched_off = SWITCHED
            .into_iter()
            .any(|rule| today.is_on(rule) && !self.is_on(rule));
        let (cut, was) = (&self.cutoff, &today.cutoff);
        let cutoff_drops = was.enabled
            && ((was.when_day_negative && !cut.when_day_negative)
                || (was.when_last_trade_lost && !cut.when_last_trade_lost));
        (self.mode == LockMode::Warn && today.mode == LockMode::Refuse)
            || switched_off
            || cutoff_drops
            || (today.daily_loss.enabled && counts_less)
            || (flatten(today) && !flatten(self))
            || self.loosens_a_number(today)
    }
}
