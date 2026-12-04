//! The trading lock: the trader's day discipline, judged before any order
//! that would open or grow exposure, on SIM, DEMO and REAL alike.
//!
//! Owner of the rules, the per-route day ledger and the judgement. Four
//! rules, each switched on by the trader and all off as shipped: a largest
//! position ([`SizeRule`]), a daily loss limit counted net, gross or as the
//! fall from the day's best ([`LossRule`]), a pause after consecutive losing
//! closes ([`PauseRule`]) and a stop every entry carries ([`StopRule`]). In
//! [`LockMode::Refuse`] a breach refuses the order whole, never trimmed; in
//! [`LockMode::Warn`] it goes and the breach is said.
//!
//! Contract:
//! - Rules are frozen per session date. The trader's file is the rules
//!   *wanted*; a day starts with them, and a change made during a day takes
//!   effect at the next session date, so loosening never unlocks today.
//!   The trader edits them through [`TradingLock::set_rules`] (`edit.rs`).
//! - The day ledger is the lock's own ([`store::DAY_FILE`]), fed close by
//!   close as the account journals them. It is never derived from the
//!   editable trade CSVs, so editing or deleting history rows changes
//!   nothing here; it survives a restart through [`store`].
//! - Only orders that open or grow exposure are judged; closes, reductions,
//!   cancels and protective-leg edits never wait (the account's doors,
//!   `account/lock.rs`).
//! - Told the time and the session date ([`TradingLock::tell`]); reads no
//!   clock. Only [`store`] touches a file.
//!
//! The account holds a [`LockHandle`]; the host hands every tab's account the
//! same one, so a route's day is one ledger whichever tab traded it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use quantick_engine::civil::CivilDate;
use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::route::Route;

mod day;
mod edit;
mod mark;
mod report;
pub mod store;

#[cfg(test)]
mod tests;

pub use day::RouteDay;
pub use edit::Preset;
pub use mark::{LockMarks, MarkBasis, MarkDisplay, SideMarks};
pub use report::{LockReport, RouteLockView};

/// Every route a day is kept for, in the order the read lists them.
pub const ROUTES: [Route; 3] = [Route::Sim, Route::Demo, Route::Real];

/// What a breach does to the order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockMode {
    /// The order is refused whole, with the rule and the number.
    #[default]
    Refuse,
    /// The order goes; the breach is said beside its acknowledgement.
    Warn,
}

/// How the daily loss is counted against its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LossBasis {
    /// The day's result: losses net of gains.
    #[default]
    Net,
    /// The sum of the day's losing closes; a gain buys nothing back.
    Gross,
    /// The fall from the day's best result (zero before any gain).
    Peak,
}

/// The largest position an entry may leave open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SizeRule {
    pub enabled: bool,
    #[schemars(with = "String")]
    pub contracts: Decimal,
}

/// How much the day may lose before entries stop until the next session date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LossRule {
    pub enabled: bool,
    /// Points times contracts, the unit of the journal's `pnl_points`.
    #[schemars(with = "String")]
    pub limit_points: Decimal,
    pub basis: LossBasis,
}

/// No entries for a while after a run of losing closes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PauseRule {
    pub enabled: bool,
    /// Losing positions in a row that start the pause.
    pub after_losses: u32,
    pub minutes: u32,
}

/// Every entry carries a stop no further than this from its price.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StopRule {
    pub enabled: bool,
    /// Price points between the entry and its stop: the loss per contract.
    #[schemars(with = "String")]
    pub max_points_per_contract: Decimal,
}

/// The trader's rules. Every rule ships off; the values are where a rule
/// starts when the trader switches it on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct LockRules {
    pub mode: LockMode,
    pub max_size: SizeRule,
    pub daily_loss: LossRule,
    pub pause: PauseRule,
    pub stop: StopRule,
}

impl Default for SizeRule {
    fn default() -> Self {
        Self {
            enabled: false,
            contracts: Decimal::TWO,
        }
    }
}

impl Default for LossRule {
    fn default() -> Self {
        Self {
            enabled: false,
            limit_points: Decimal::from(1200),
            basis: LossBasis::Net,
        }
    }
}

impl Default for PauseRule {
    fn default() -> Self {
        Self {
            enabled: false,
            after_losses: 2,
            minutes: 10,
        }
    }
}

impl Default for StopRule {
    fn default() -> Self {
        Self {
            enabled: false,
            max_points_per_contract: Decimal::from(500),
        }
    }
}

/// Which rule a refusal or a warning stands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LockRule {
    MaxSize,
    DailyLoss,
    Pause,
    Stop,
}

impl LockRule {
    /// The stable wire name.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::MaxSize => "max_size",
            Self::DailyLoss => "daily_loss",
            Self::Pause => "pause",
            Self::Stop => "stop",
        }
    }

    /// The rule as the trader names it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MaxSize => "max size",
            Self::DailyLoss => "day loss limit",
            Self::Pause => "pause after losses",
            Self::Stop => "stop distance",
        }
    }
}

/// A rule an entry breaks, in the trader's words with the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockRefusal {
    pub rule: LockRule,
    pub sentence: String,
}

/// The lock's word on one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// Warn mode: the order goes and this is said.
    Warn(LockRefusal),
    Refuse(LockRefusal),
}

/// What an entry would do, as the lock measures it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The position the order leaves on its side once it fills.
    pub exposure: Decimal,
    /// Price points from the entry to its stop; `None` without a stop.
    pub stop_points: Option<Decimal>,
}

/// One session date's rules in force and each route's ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockDay {
    /// `YYYY-MM-DD` in the display timezone.
    pub session_date: String,
    /// The rules frozen when the day started.
    pub rules: LockRules,
    /// By route id (`sim`, `demo`, `real`).
    #[serde(default)]
    pub routes: BTreeMap<String, RouteDay>,
}

/// The rules wanted, the day in force and the time told. See the module docs.
#[derive(Debug, Default)]
pub struct TradingLock {
    wanted: LockRules,
    day: Option<LockDay>,
    now_ms: i64,
    /// The day moved since the host last saved it.
    changed: bool,
    /// The rules wanted changed since the host last saved them.
    rules_changed: bool,
}

impl TradingLock {
    /// A lock wanting `wanted`, resuming `day` when the store had one.
    #[must_use]
    pub fn new(wanted: LockRules, day: Option<LockDay>) -> Self {
        Self {
            wanted,
            day,
            now_ms: 0,
            changed: false,
            rules_changed: false,
        }
    }

    /// The host's time and session date. A later date starts a fresh day
    /// under the rules wanted now; the same or an earlier one keeps the day.
    pub fn tell(&mut self, now_ms: i64, date: CivilDate) {
        self.now_ms = now_ms;
        let iso = date.iso();
        if self.day.as_ref().is_some_and(|day| day.session_date >= iso) {
            return;
        }
        self.day = Some(LockDay {
            session_date: iso,
            rules: self.wanted.clone(),
            routes: BTreeMap::new(),
        });
        self.changed = true;
    }

    /// Count one close journaled on `route`, at the time last told.
    pub fn record_close(&mut self, route: Route, trade: &ClosedTrade) {
        let now_ms = self.now_ms;
        let Some(day) = &mut self.day else {
            return;
        };
        let route_day = day.routes.entry(route.id().to_owned()).or_default();
        route_day.record(&day.rules, trade, now_ms);
        self.changed = true;
    }

    /// Judge an order that would open or grow exposure on `route`; `None`
    /// judges the day's rules alone — what stands against any entry.
    #[must_use]
    pub fn judge(&self, route: Route, entry: Option<&Entry>) -> Verdict {
        let Some(day) = &self.day else {
            return Verdict::Pass;
        };
        let rules = &day.rules;
        let ledger = day.routes.get(route.id());
        let breach = ledger
            .and_then(|ledger| ledger.day_breach(rules, self.now_ms))
            .or_else(|| entry.and_then(|entry| entry_breach(rules, entry)));
        match (breach, rules.mode) {
            (None, _) => Verdict::Pass,
            (Some(refusal), LockMode::Refuse) => Verdict::Refuse(refusal),
            (Some(refusal), LockMode::Warn) => Verdict::Warn(refusal),
        }
    }

    /// The day as a caller reads it.
    #[must_use]
    pub fn report(&self) -> LockReport {
        report::of(&self.wanted, self.day.as_ref(), self.now_ms)
    }

    /// Where `basis` would lock `route`'s day and bring it back to zero, on
    /// a `tick` grid ([`mark`]); `None` while the daily-loss rule is off.
    #[must_use]
    pub fn marks(&self, route: Route, basis: &MarkBasis, tick: Decimal) -> Option<LockMarks> {
        let rules = self.day.as_ref().map_or(&self.wanted, |day| &day.rules);
        let empty = RouteDay::default();
        let ledger = (self.day.as_ref())
            .and_then(|day| day.routes.get(route.id()))
            .unwrap_or(&empty);
        mark::of(route.id(), rules, ledger, basis, tick)
    }

    /// The day to save, once after each change.
    pub fn take_changed(&mut self) -> Option<LockDay> {
        std::mem::take(&mut self.changed)
            .then(|| self.day.clone())
            .flatten()
    }

    /// The trader's edit: `rules` become the rules wanted, which the next
    /// session date starts with; today's stay as they are (`edit.rs`).
    ///
    /// # Errors
    ///
    /// A number the rules cannot hold, named; nothing changed.
    pub fn set_rules(&mut self, rules: LockRules) -> Result<(), String> {
        rules.validate()?;
        if self.wanted != rules {
            self.wanted = rules;
            self.rules_changed = true;
        }
        Ok(())
    }

    /// The rules wanted to save, once after each edit.
    pub fn take_rules_changed(&mut self) -> Option<LockRules> {
        std::mem::take(&mut self.rules_changed).then(|| self.wanted.clone())
    }
}

/// The size or stop rule an entry breaks, in that order.
fn entry_breach(rules: &LockRules, entry: &Entry) -> Option<LockRefusal> {
    let size = &rules.max_size;
    if size.enabled && entry.exposure > size.contracts {
        return Some(LockRefusal {
            rule: LockRule::MaxSize,
            sentence: format!(
                "this order leaves {} contracts open - over your limit of {}",
                fmt(entry.exposure),
                fmt(size.contracts),
            ),
        });
    }
    let stop = &rules.stop;
    if !stop.enabled {
        return None;
    }
    let limit = fmt(stop.max_points_per_contract);
    match entry.stop_points {
        None => Some(format!(
            "this entry carries no stop - every entry needs one within {limit} pts per contract"
        )),
        Some(points) if points > stop.max_points_per_contract => Some(format!(
            "this entry's stop is {} pts away per contract - over your limit of {limit} pts",
            fmt(points),
        )),
        Some(_) => None,
    }
    .map(|sentence| LockRefusal {
        rule: LockRule::Stop,
        sentence,
    })
}

fn fmt(value: Decimal) -> String {
    crate::format::fmt_decimal(value)
}

/// The lock as every tab's account shares it: one per host, cloned into
/// each account. Every method borrows for its own length only, so no caller
/// can hold the lock across another's turn.
#[derive(Debug, Clone, Default)]
pub struct LockHandle(Rc<RefCell<TradingLock>>);

impl LockHandle {
    #[must_use]
    pub fn new(lock: TradingLock) -> Self {
        Self(Rc::new(RefCell::new(lock)))
    }

    /// [`TradingLock::tell`].
    pub fn tell(&self, now_ms: i64, date: CivilDate) {
        self.0.borrow_mut().tell(now_ms, date);
    }

    /// [`TradingLock::record_close`].
    pub fn record_close(&self, route: Route, trade: &ClosedTrade) {
        self.0.borrow_mut().record_close(route, trade);
    }

    /// [`TradingLock::judge`].
    #[must_use]
    pub fn judge(&self, route: Route, entry: Option<&Entry>) -> Verdict {
        self.0.borrow().judge(route, entry)
    }

    /// [`TradingLock::report`].
    #[must_use]
    pub fn report(&self) -> LockReport {
        self.0.borrow().report()
    }

    /// [`TradingLock::marks`].
    #[must_use]
    pub fn marks(&self, route: Route, basis: &MarkBasis, tick: Decimal) -> Option<LockMarks> {
        self.0.borrow().marks(route, basis, tick)
    }

    /// [`TradingLock::take_changed`].
    #[must_use]
    pub fn take_changed(&self) -> Option<LockDay> {
        self.0.borrow_mut().take_changed()
    }

    /// [`TradingLock::set_rules`].
    ///
    /// # Errors
    ///
    /// A number the rules cannot hold.
    pub fn set_rules(&self, rules: LockRules) -> Result<(), String> {
        self.0.borrow_mut().set_rules(rules)
    }

    /// [`TradingLock::take_rules_changed`].
    #[must_use]
    pub fn take_rules_changed(&self) -> Option<LockRules> {
        self.0.borrow_mut().take_rules_changed()
    }
}
