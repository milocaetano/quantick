//! The trading lock: the trader's day discipline, judged before any order
//! that would open or grow exposure, on SIM, DEMO and REAL alike.
//!
//! Owner of the rules and the judgement; the day is [`crate::kept_day`]'s. Four
//! rules, each switched on by the trader and all off as shipped: a largest
//! position ([`SizeRule`]), a daily loss limit counted net, gross or as the
//! fall from the day's best ([`LossRule`]), a pause after consecutive losing
//! closes ([`PauseRule`]), a stop every entry carries ([`StopRule`]) and no
//! entries from a local time on while the day is down or its last position
//! lost ([`CutoffRule`]).
//! While the daily loss limit is on, what is left of it — the open
//! positions' result included — sizes every entry and bounds its stop, and
//! [`FlattenRule`] flattens the route once the day passes the limit by its
//! overshoot (`budget.rs`). In [`LockMode::Refuse`] an entry over the size
//! allowed is trimmed to it and any other breach refuses the order; in
//! [`LockMode::Warn`] it goes whole and the breach is said, and the
//! auto-flatten only says so.
//!
//! Contract:
//! - Rules are frozen per session date unless today is quiet. The trader's
//!   file is the rules *wanted*; a day starts with them, and while it is
//!   quiet — no close on any route, no fired auto-flatten, no losing run,
//!   and every seat told and flat — it takes them again at every edit and,
//!   after a load, at the first time told with every seat flat. Otherwise
//!   a change takes effect at the next session date, so loosening never
//!   unlocks today, nor a position held. The trader edits them through
//!   [`TradingLock::set_rules`] (`edit.rs`); an agent's set that loosens
//!   today's rules waits for the next session date even on a quiet day
//!   ([`TradingLock::set_rules_by`]).
//! - The day's ledger has its own files ([`store::DAY_FILE`]), fed close by
//!   close as the account journals them. It is never derived from the
//!   editable trade CSVs, so editing or deleting history rows changes
//!   nothing here; it survives a restart through [`store`].
//! - Only orders that open or grow exposure are judged; closes, reductions
//!   and cancels never wait. A protective-leg edit on such an order asks
//!   only when it loosens the stop, and only the stop rules, and so does one
//!   on the position (the account's doors, `account/lock.rs`).
//! - An order larger than the position it is against is sized whole, a market
//!   reversal too: that position's stop may fill first.
//! - Told the time, the session date and the local time of day
//!   ([`TradingLock::tell`]); reads no clock. Only [`store`] touches a file.
//! - The open result is told, never read or saved: each account holds a
//!   [`LockSeat`] and tells its open points ([`LockSeat::tell_open`]); a
//!   route's is the sum of its seats, and a seat leaves with its account.
//! - The auto-flatten fires once per route and session date, saved with the
//!   day, so a restart sends nothing again ([`TradingLock::check_flatten`]).
//!
//! The account holds a [`LockSeat`] on a [`LockHandle`]; the host hands every
//! tab's account the same handle, so a route's day is one ledger whichever tab
//! traded it.

use crate::error::PaperError;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use quantick_engine::civil::CivilDate;
use quantick_trading::{AccountFacts, ClosedTrade};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub use crate::kept_day::ClockTime;
use crate::kept_day::{DayLock, KeptDay};
use crate::plugin_api::notices::Tighten;
use crate::plugin_api::{Ask, Failure, OrderGate, Question, Rule};
use crate::route::{AccountKey, Actor, Route};

mod account_day;
mod budget;
mod close_due;
mod day;
mod edit;
mod mark;
mod moved;
mod replay;
mod report;
mod required;
mod rule_fields;
mod rules_file;
pub mod store;
mod unread_day;

#[cfg(test)]
mod tests;

pub use crate::kept_day::{Flattened, RouteAsset, RouteDay};
pub use crate::plugin_api::{Answer, Entry, Reason};
pub use account_day::{AccountDay, SumUnknown};
pub(crate) use close_due::{LONGEST_STEP_MS, flat_for};
pub use edit::{EditDay, Preset};
pub use mark::{LockMarks, MarkBasis, MarkDisplay, SideMarks};
pub use moved::{AssetMove, MovedSection};
pub use report::{AssetDay, DayUnknown, EditTakesEffect, LockReport, RouteLockView};
pub use rule_fields::{RULE_FIELDS, RuleField};
pub use rules_file::{LockRulesState, NotSaved};
pub use unread_day::{DayRead, DayRetry};

use day::Today;
use required::MustAnswer;
use unread_day::{Counted, DayFiles};

/// What is said of a day a lost file held some of, once that file is no more.
const LOST_DAY: &str = "a file with some of today's rules, losses or locks was damaged or lost";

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

impl LossBasis {
    /// How the loss is counted, as the trader reads it.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Net => "net result",
            Self::Gross => "gross losses",
            Self::Peak => "fall from the day's best",
        }
    }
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
    /// What is left of the limit that each contract of an entry needs: the
    /// size allowed is what is left over this, rounded down.
    #[schemars(with = "String")]
    pub contract_margin_points: Decimal,
    /// While less than one contract's margin is left, one last contract is
    /// still allowed as long as at least this is left.
    #[schemars(with = "String")]
    pub final_contract_points: Decimal,
}

/// Flatten the route once the day's loss, open positions included, passes
/// the daily limit by `overshoot_points`, then keep it locked for the date.
/// Acts only while the daily loss limit is on; in warn mode it only says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FlattenRule {
    pub enabled: bool,
    /// Past the daily limit, in points times contracts. Also the slack an
    /// entry's stop may take beyond what is left of the limit.
    #[schemars(with = "String")]
    pub overshoot_points: Decimal,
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

/// From `at`, no entries for the day once a condition on holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CutoffRule {
    pub enabled: bool,
    #[schemars(with = "String")]
    pub at: ClockTime,
    pub when_day_negative: bool,
    pub when_last_trade_lost: bool,
}

/// The trader's rules. Every rule ships off; the values are where a rule
/// starts when the trader switches it on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
#[schemars(transform = rule_defaults_once)]
pub struct LockRules {
    /// `false`: every rule off (an asset's section frees that asset).
    #[serde(skip_serializing_if = "is_true")]
    pub enabled: bool,
    pub mode: LockMode,
    pub max_size: SizeRule,
    pub daily_loss: LossRule,
    pub pause: PauseRule,
    pub stop: StopRule,
    pub auto_flatten: FlattenRule,
    pub cutoff: CutoffRule,
    /// Rule sets by asset, each replacing these whole for it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, LockRules>,
}

impl Default for LockRules {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: LockMode::default(),
            max_size: SizeRule::default(),
            daily_loss: LossRule::default(),
            pause: PauseRule::default(),
            stop: StopRule::default(),
            auto_flatten: FlattenRule::default(),
            cutoff: CutoffRule::default(),
            assets: BTreeMap::new(),
        }
    }
}

/// The rules of an asset whose section switches them off.
static OFF: std::sync::LazyLock<LockRules> = std::sync::LazyLock::new(|| LockRules {
    enabled: false,
    ..LockRules::default()
});

impl LockRules {
    /// The rules judging `asset`: its own section (`[assets.WIN]`, which
    /// holds no sections), else these; every rule off while the one that
    /// applies is switched off.
    #[must_use]
    pub fn for_asset(&self, asset: &str) -> &Self {
        let rules = self.assets.get(asset).unwrap_or(self);
        if rules.enabled { rules } else { &OFF }
    }

    /// Whether `asset`'s orders are refused or only warned: its section's
    /// mode, else these rules'. Read even while that section's rules are
    /// off, since it also decides the risk per trade.
    #[must_use]
    pub fn mode_for(&self, asset: &str) -> LockMode {
        self.assets.get(asset).unwrap_or(self).mode
    }
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's signature")]
fn is_true(value: &bool) -> bool {
    *value
}

/// Each rule's fields carry their own defaults, so the whole rule's default
/// repeated on its property only inflates every call that carries the rules.
fn rule_defaults_once(schema: &mut schemars::Schema) {
    let properties = schema
        .get_mut("properties")
        .and_then(|value| value.as_object_mut());
    for property in properties
        .into_iter()
        .flat_map(|properties| properties.values_mut())
    {
        if property
            .get("default")
            .is_some_and(|value| value.is_object())
        {
            property
                .as_object_mut()
                .map(|property| property.remove("default"));
        }
    }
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
            limit_points: Decimal::from(1000),
            basis: LossBasis::Net,
            contract_margin_points: Decimal::from(250),
            final_contract_points: Decimal::from(100),
        }
    }
}

impl Default for FlattenRule {
    fn default() -> Self {
        Self {
            enabled: true,
            overshoot_points: Decimal::from(100),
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

impl Default for CutoffRule {
    fn default() -> Self {
        Self {
            enabled: false,
            at: ClockTime::hm(12, 0),
            when_day_negative: true,
            when_last_trade_lost: true,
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
    // Also a stop taken off. The line below is in a published schema.
    /// An entry's stop would lose more than is left of the day's limit.
    StopBudget,
    /// The day passed its limit by the overshoot and was flattened.
    AutoFlatten,
    /// Left out of the published v1 schema, whose `LockRule` union may not
    /// grow: its wire reads null where it stands ([`RouteLockView::rule`]).
    #[schemars(skip)]
    Cutoff,
    /// The trader locked the route and asset for the day
    /// ([`TradingLock::lock_now`]); kept out of the v1 union like the cutoff.
    #[schemars(skip)]
    Manual,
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
            Self::StopBudget => "stop_budget",
            Self::AutoFlatten => "auto_flatten",
            Self::Cutoff => "cutoff",
            Self::Manual => "manual",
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
            Self::StopBudget => "stop within the day's budget",
            Self::AutoFlatten => "auto-flatten",
            Self::Cutoff => "no entries after cutoff",
            Self::Manual => "locked by the trader",
        }
    }
}

/// A rule an entry breaks, in the trader's words with the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockRefusal {
    pub rule: LockRule,
    pub sentence: String,
}

impl From<LockRefusal> for Reason {
    fn from(refusal: LockRefusal) -> Self {
        let rule = Rule {
            id: refusal.rule.id(),
            name: refusal.rule.name(),
        };
        Self {
            rule,
            sentence: refusal.sentence,
            question: None,
        }
    }
}

/// One session date as its file holds it ([`store::DAY_FILE`]): the rules in
/// force and each route's ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockDay {
    /// `YYYY-MM-DD` in the display timezone.
    pub session_date: String,
    /// The rules frozen at the day's first activity.
    pub rules: LockRules,
    /// By route and asset ([`RouteAsset::key`]: `real:WIN`); a bare route
    /// id is a ledger from before assets.
    #[serde(default)]
    pub routes: BTreeMap<String, RouteDay>,
    /// The kill switch tripped this session date: no entry on any route or
    /// asset until the next one, whatever clears it ([`TradingLock::trip_day`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub killed: bool,
}

/// The lock's own close on a broker route ([`TradingLock::followed_close`]),
/// and what `account/auto_flatten.rs` saw of it so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FollowedClose {
    pub symbol: String,
    /// It was sent, and is neither done nor known to have failed.
    pub on_its_way: bool,
    /// The trader was told that the position is open.
    pub said: bool,
    /// The trader was told that no result came in time.
    pub overdue: bool,
    /// The last refusal or lost answer heard.
    pub why: Option<String>,
    /// The state count when nothing was in flight any more; the position
    /// counts from the next state on.
    pub quiet_at: Option<u64>,
    /// The time told last, and how long the result was waited for.
    pub told_ms: Option<i64>,
    pub waited_ms: i64,
    /// What the trader was told of the cancels that never reached the broker.
    pub uncancelled: Vec<String>,
}

/// Whose a broker route's due flatten is, until it is sent.
#[derive(Debug, Clone, Default)]
pub struct DueAccount {
    /// The account the lock fired on: no other gets the close. `None` if none
    /// was known, and then none gets it.
    pub of: Option<AccountFacts>,
    /// Where something was, or may have been, open or working when it fired: no
    /// other contract gets the close. `None` if nothing was: then none gets it.
    pub symbol: Option<String>,
    /// The accounts and contracts where it was told that nothing is sent.
    pub said_on: BTreeSet<(Option<AccountKey>, String)>,
    /// The trader was told that it is not sent: its sending is said too.
    pub told: bool,
    /// How long, in told time, that account has read as holding nothing there
    /// without a break, and the time told last.
    pub flat: Option<(i64, i64)>,
}

/// The rules wanted, the day in force and the time told. See the module docs.
#[derive(Debug, Default)]
pub struct TradingLock {
    wanted: LockRules,
    day: Option<Today>,
    now_ms: i64,
    /// The local time of day told with `now_ms`.
    time: ClockTime,
    /// The day moved since the host last saved it.
    changed: bool,
    /// A close stood until later than its saved record says: saved with the
    /// next change, once the clock is set back, and at exit.
    stood_later: bool,
    /// The clock was set back since.
    set_back: bool,
    /// The rules wanted changed since the host last saved them.
    rules_changed: bool,
    /// The rules wanted are an agent's loosening of today's: no quiet day
    /// adopts them, the next session date starts with them.
    wait: bool,
    /// The host told a date in this run: a day the store had is today's
    /// only once a tell confirms it.
    dated: bool,
    /// Each seat holding a position: its route id and open points
    /// ([`LockSeat`]). A seat absent here is flat, or never told.
    open: BTreeMap<u64, (String, Decimal)>,
    seats: u64,
    /// The seats alive, and those of them that told once.
    live: BTreeSet<u64>,
    told: BTreeMap<u64, String>,
    /// Routes whose auto-flatten fired in this run, in refuse mode, with
    /// when: what the accounts on them still have to flatten. Never saved,
    /// so a restart sends nothing again.
    due: BTreeMap<String, i64>,
    /// Broker routes whose due flatten was sent ([`Self::claim_flatten`]), and
    /// whose it is.
    sent: BTreeMap<String, Option<DueAccount>>,
    /// Per broker route, the lock's close until the broker shows it done. The
    /// route's, as the venue may be at another tab when the answer comes.
    followed: BTreeMap<&'static str, FollowedClose>,
    /// Per key in `due` of a broker route, whose the unsent flatten is.
    due_accounts: BTreeMap<String, DueAccount>,
    /// The broker's state count when its link was last down: at that count,
    /// what it shows is from before.
    unread_at: Option<u64>,
    /// Whether the rules file read (`rules_file.rs`).
    rules_file: LockRulesState,
    /// The last rules that read, kept to restore while the file does not.
    last_good: Option<LockRules>,
    /// What the store's last writes failed to keep.
    not_saved: NotSaved,
    /// What the day's two files could not say (`unread_day.rs`).
    files: DayFiles,
    /// The lock that should be on (`required.rs`).
    must: MustAnswer,
    /// A recording's own (`replay.rs`): its day is no live one and has no file.
    replay: bool,
    /// The assets a family took over (`moved.rs`).
    moves: moved::Moves,
}

impl TradingLock {
    /// A lock wanting `wanted`, resuming `day` when the store had one. A
    /// quiet day takes the rules wanted once every seat told it is flat
    /// ([`Self::tell`]).
    #[must_use]
    pub fn new(wanted: LockRules, day: Option<LockDay>) -> Self {
        Self {
            wanted,
            day: day.map(Today::from),
            now_ms: 0,
            time: ClockTime::default(),
            changed: false,
            stood_later: false,
            set_back: false,
            rules_changed: false,
            wait: false,
            dated: false,
            open: BTreeMap::new(),
            seats: 0,
            due: BTreeMap::new(),
            sent: BTreeMap::new(),
            followed: BTreeMap::new(),
            due_accounts: BTreeMap::new(),
            unread_at: None,
            live: BTreeSet::new(),
            told: BTreeMap::new(),
            rules_file: LockRulesState::Read,
            last_good: None,
            not_saved: NotSaved::default(),
            files: DayFiles::default(),
            must: MustAnswer::default(),
            replay: false,
            moves: BTreeMap::new(),
        }
    }

    /// Whether an edit made now changes today's rules: no agent's
    /// loosening waits, and the day is [`Self::quiet_now`].
    fn edits_today(&self) -> bool {
        !self.wait && self.quiet_now()
    }

    /// The day is quiet, every seat told and none holds a position: an edit
    /// that does not wait as an agent's loosening is today's. One whose losses are
    /// not known is not quiet.
    fn quiet_now(&self) -> bool {
        self.day.as_ref().is_none_or(|day| day.kept.quiet())
            && self.live.iter().all(|seat| self.told.contains_key(seat))
            && self.open.is_empty()
            && !self.day_is_unknown()
    }

    /// While an edit changes today's rules, they become the rules wanted.
    fn adopt_while_quiet(&mut self) {
        // Rules nobody could read are not the ones to go by.
        if self.rules_unknown() || !self.edits_today() {
            return;
        }
        if let Some(day) = self.day.as_mut()
            && day.rules != self.wanted
        {
            day.rules = self.wanted.clone();
            self.changed = true;
        }
    }

    /// The host's time, session date and local time of day. A later date
    /// starts a fresh day under the rules wanted now; the same or an earlier
    /// one keeps the day, and from the cutoff trips it on each route it
    /// holds. A quiet day the store had takes the rules wanted here, once
    /// seats exist and all told they are flat: before that, a position
    /// nobody told of yet may be held.
    pub fn tell(&mut self, now_ms: i64, date: CivilDate, time: ClockTime) {
        self.now_ms = now_ms;
        self.set_back |= time < self.time;
        self.time = time;
        let was_dated = std::mem::replace(&mut self.dated, true);
        let iso = date.iso();
        if !was_dated {
            self.choose_day(&iso);
            self.settle_files();
        }
        if (self.day.as_ref()).is_some_and(|day| *day.kept.session_date() >= *iso) {
            if !self.live.is_empty() {
                self.adopt_while_quiet();
            }
            self.trip_cutoff();
            self.files.tell(time);
            return;
        }
        self.files.new_date(was_dated);
        self.files.tell(time);
        self.day = Some(Today {
            rules: self.wanted.clone(),
            kept: KeptDay::new(iso),
        });
        self.due.clear();
        self.sent.clear();
        self.followed.clear();
        self.due_accounts.clear();
        self.wait = false;
        self.changed = true;
        self.must.unruled = self.must.rules && self.last_good.is_none();
        if was_dated {
            self.day_is_known();
        } else {
            self.open_day();
        }
    }

    /// Count one close journaled on `at` (a partial exit is one), at the time last told.
    pub fn record_close<'a>(&mut self, at: impl Into<RouteAsset<'a>>, trade: &ClosedTrade) {
        self.count_on(at.into(), Counted::Close(trade.clone()));
    }

    /// Count on `at`'s ledger under its rules, if a day runs, and keep the cutoff.
    fn count_on(&mut self, at: RouteAsset<'_>, counted: Counted) {
        let Some(day) = &mut self.day else {
            return;
        };
        let key = at.key();
        day.count(&key, &counted, self.now_ms, self.time);
        self.files.count(key, counted, self.now_ms, self.time);
        self.changed = true;
        self.trip_cutoff();
    }

    /// Keep the cutoff on every route whose day it holds now.
    fn trip_cutoff(&mut self) {
        if let Some(day) = &mut self.day {
            // With the rule, so that the closes tell a script what it went by.
            self.stood_later |= day.kept.tell(self.time);
            self.changed |= day.trip_cutoff(self.time, self.now_ms);
        }
    }

    /// The mode `asset` trades under now: today's rules, else the rules
    /// wanted before any day began ([`LockRules::mode_for`]).
    #[must_use]
    pub fn mode(&self, asset: &str) -> LockMode {
        let rules = self.day.as_ref().map_or(&self.wanted, |day| &day.rules);
        rules.mode_for(asset)
    }

    /// Judge an order that would open or grow exposure on `at`; `None`
    /// judges the day's rules alone — what stands against any entry.
    #[must_use]
    pub fn judge<'a>(&self, at: impl Into<RouteAsset<'a>>, entry: Option<&Entry>) -> Answer {
        let at = at.into();
        let empty = RouteDay::default();
        let Some(day) = &self.day else {
            return match (self.untold_rules(at), entry) {
                (Some(rules), Some(entry)) => {
                    budget::judge_entry(rules, &empty, self.open_points(at), entry)
                }
                _ => Answer::Pass,
            };
        };
        let rules = day.rules.for_asset(at.asset);
        let ledger = day.kept.ledger(at).unwrap_or(&empty);
        let open = self.open_points(at);
        if let Some(killed) = self.kill_refusal() {
            return killed;
        }
        if let Some(breach) = day.breach(at, rules, self.now_ms, open, &self.moves) {
            return if breach.always {
                Answer::Refuse(breach.refusal.into())
            } else {
                said(rules.mode, breach.refusal)
            };
        }
        entry.map_or(Answer::Pass, |entry| {
            budget::judge_entry(rules, ledger, open, entry)
        })
    }

    /// What a kill switch tripped today says to every entry.
    fn kill_refusal(&self) -> Option<Answer> {
        self.tripped_today().then(|| {
            let sentence = "kill switch tripped today - no entries until tomorrow".into();
            let rule = LockRule::Manual;
            Answer::Refuse(LockRefusal { rule, sentence }.into())
        })
    }

    /// Judge the stop a working entry that would grow exposure on `route`, or
    /// its open position, is edited to, by the stop rules alone: an edit that
    /// loosens it.
    /// Nothing the day holds against new entries asks. `farthest` is the
    /// farthest stop it leaves, `None` when it takes one off. `own` is that
    /// position's open points, which its stop would replace.
    #[must_use]
    pub fn judge_stop<'a>(
        &self,
        at: impl Into<RouteAsset<'a>>,
        entry: &Entry,
        farthest: Option<Decimal>,
        own: Decimal,
    ) -> Answer {
        let at = at.into();
        let day = self.day.as_ref();
        let Some(rules) = day.map_or_else(
            || self.untold_rules(at),
            |day| Some(day.rules.for_asset(at.asset)),
        ) else {
            return Answer::Pass;
        };
        let empty = RouteDay::default();
        let ledger = day.and_then(|day| day.kept.ledger(at)).unwrap_or(&empty);
        budget::judge_stop(rules, ledger, self.open_points(at) - own, entry, farthest)
    }

    /// The open points every seat on `at` last told, summed.
    #[must_use]
    pub fn open_points<'a>(&self, at: impl Into<RouteAsset<'a>>) -> Decimal {
        let key = at.into().key();
        (self.open.values())
            .filter(|(id, _)| *id == key)
            .map(|(_, points)| *points)
            .sum()
    }

    /// Whether `route`'s day, open positions included, passed the daily
    /// limit by the overshoot: the first time it does, the fired state is
    /// kept with the day, the day locks, and in refuse mode the route is due
    /// to flatten ([`Self::flatten_due`]). The sentence to say, then only.
    pub fn check_flatten<'a>(&mut self, at: impl Into<RouteAsset<'a>>) -> Option<String> {
        let at = at.into();
        let open = self.open_points(at);
        let now_ms = self.now_ms;
        let day = self.day.as_mut()?;
        let rules = day.rules.for_asset(at.asset);
        // A route's day is kept only once something happened on it.
        let empty = RouteDay::default();
        let ledger = day.kept.ledger(at).unwrap_or(&empty);
        let loss_points = budget::flattens_at(rules, ledger, open)?;
        let sentence = day::flatten_sentence(rules, loss_points, day::CLOSING);
        let fired = Flattened {
            at_ms: now_ms,
            loss_points,
        };
        let refuses = rules.mode == LockMode::Refuse;
        let lock = DayLock::AutoFlatten(fired, day::flatten_sentence(rules, loss_points, ""));
        day.kept.lock(&at.key(), lock, refuses, now_ms);
        if refuses {
            self.due.insert(at.key(), now_ms);
        }
        self.changed = true;
        Some(sentence)
    }

    /// When `route`'s auto-flatten fired in this run, while it is due: the
    /// mark an account keeps so it flattens once for it.
    #[must_use]
    pub fn flatten_due<'a>(&self, at: impl Into<RouteAsset<'a>>) -> Option<i64> {
        self.due.get(&at.into().key()).copied()
    }

    /// Whether the lock can still close a position on `at` by itself today:
    /// refuse mode, with the daily limit and its auto-flatten on, and its one
    /// close not used up.
    #[must_use]
    pub fn closes<'a>(&self, at: impl Into<RouteAsset<'a>>) -> bool {
        let at = at.into();
        let key = at.key();
        let waits = self.due.contains_key(&key) && !self.sent.contains_key(&key);
        (self.day.as_ref()).is_some_and(|day| {
            let rules = day.rules.for_asset(at.asset);
            let fired = (day.kept.ledger(at)).is_some_and(|ledger| ledger.flattened.is_some());
            rules.mode == LockMode::Refuse
                && rules.daily_loss.enabled
                && rules.auto_flatten.enabled
                && (waits || !fired)
        })
    }

    /// Claim `route`'s due flatten for the broker venue that holds the
    /// route: `true` once per firing. The venue moves between accounts as
    /// the trader switches tabs, so the claim is the route's, not an
    /// account's; each simulator is its own account's and keeps its own.
    pub fn claim_flatten<'a>(&mut self, at: impl Into<RouteAsset<'a>>) -> bool {
        let key = at.into().key();
        if !self.due.contains_key(&key) || self.sent.contains_key(&key) {
            return false;
        }
        let due = self.due_accounts.remove(&key);
        self.sent.insert(key, due);
        true
    }

    /// Nothing of `at`'s claimed flatten was sent: it is due again, on the
    /// account it fired on alone. `false` if that is not known.
    pub fn unclaim_flatten(&mut self, at: RouteAsset<'_>) -> bool {
        let key = at.key();
        let due = self.sent.get(&key).cloned().flatten();
        due.is_some_and(|due| {
            self.sent.remove(&key);
            self.due_accounts.insert(key, due);
            true
        })
    }

    /// The close of `route` the lock follows, if there is one.
    #[must_use]
    pub fn followed_close(&self, route: Route) -> Option<FollowedClose> {
        self.followed.get(route.id()).cloned()
    }

    /// Follow `close` on `route` from here on, or no close any more.
    pub fn follow_close(&mut self, route: Route, close: Option<FollowedClose>) {
        match close {
            Some(close) => self.followed.insert(route.id(), close),
            None => self.followed.remove(route.id()),
        };
    }

    /// The trader's "lock now": no entries on `at` for the rest of the
    /// session date, kept with the day like the daily limit's lock, so a
    /// restart keeps it and no edit lifts it; closes and reductions still
    /// go. Locking twice changes nothing.
    ///
    /// # Errors
    ///
    /// No asset is named (an empty one, or one with `:`), or no session
    /// date is told yet: there is no day to lock.
    pub fn lock_now(&mut self, at: RouteAsset<'_>) -> Result<(), PaperError> {
        let now_ms = self.now_ms;
        let day = self.day_to_shut(at)?;
        let new = day.kept.lock(&at.key(), DayLock::Manual, false, now_ms);
        self.changed |= new;
        Ok(())
    }

    /// The trader's pause: no entries on `at` for `minutes` from now, in warn mode
    /// too, kept with the day as [`Self::lock_now`]'s lock is; closes and
    /// reductions still go. It never ends a longer one, and it ends with the day.
    ///
    /// # Errors
    ///
    /// As [`Self::lock_now`].
    pub fn pause_now(&mut self, at: RouteAsset<'_>, minutes: u16) -> Result<(), PaperError> {
        let until_ms = self.now_ms + i64::from(minutes) * day::MINUTE_MS;
        let new = (self.day_to_shut(at)?.kept).pause_asked(&at.key(), until_ms);
        self.changed |= new;
        Ok(())
    }

    /// The day a lock of the trader's own on `at` is kept on.
    fn day_to_shut(&mut self, at: RouteAsset<'_>) -> Result<&mut Today, PaperError> {
        if at.asset.trim().is_empty() || at.asset.contains(':') {
            return Err(PaperError::invalid(format!(
                "asset '{}' names no market to lock",
                at.asset
            )));
        }
        let dated = self.dated;
        (self.day.as_mut())
            .filter(|_| dated)
            .ok_or_else(|| PaperError::refused("no session date is told yet - nothing to lock"))
    }

    /// The kill switch tripped: every entry on every route and asset is
    /// refused for the rest of the session date, kept with the day.
    ///
    /// # Errors
    ///
    /// No session date is told yet: there is no day to lock.
    pub fn trip_day(&mut self) -> Result<(), PaperError> {
        let day = (self.day.as_mut()).filter(|_| self.dated);
        let day = day.ok_or_else(|| PaperError::refused("no session date is told yet"))?;
        self.changed |= day.kept.kill(self.now_ms);
        Ok(())
    }

    /// Whether the kill switch tripped this session date, which refuses every
    /// entry until the next one also once it is off ([`Self::trip_day`]).
    #[must_use]
    pub fn tripped_today(&self) -> bool {
        self.day.as_ref().is_some_and(|day| day.kept.killed())
    }

    /// The day as a caller reads it.
    #[must_use]
    pub fn report(&self) -> LockReport {
        let no_answer = self.no_answer();
        // As an order hears it: a tripped kill switch first.
        let refusal = no_answer.map(|why| match self.kill_refusal() {
            Some(Answer::Refuse(killed)) => killed.sentence,
            _ => why.of_entry().sentence,
        });
        let mut report = LockReport {
            replay: self.replay,
            rules_file: self.rules_file.clone(),
            not_saved: self.not_saved.clone(),
            day_unread: self.day_unread(),
            day_disagreement: self.files.disagreement(),
            no_answer,
            unconfirmed_closes: self.unconfirmed_closes().collect(),
            moved_sections: self.moved_sections().collect(),
            edit_takes_effect: EditTakesEffect::of(self.quiet_now()),
            ..report::of(
                &self.wanted,
                self.day.as_ref(),
                &self.moves,
                self.now_ms,
                &self.told,
                refusal.as_deref(),
                &|at| self.open_points(at),
            )
        };
        // It keeps no broker's day: a calm row would say one is free.
        (report.routes).retain(|row| !self.replay || row.route == Route::Sim.id());
        report
    }

    /// The lock as a set answers it: [`Self::report`], whose
    /// `edit_takes_effect` names when that set's own rules take effect -
    /// the next session while they wait as an agent's loosening.
    #[must_use]
    pub fn edit_report(&self) -> LockReport {
        let mut report = self.report();
        if self.wait {
            report.edit_takes_effect = EditTakesEffect::NextSession;
        }
        report
    }

    /// Where `basis` would lock `route`'s day and bring it back to zero, on
    /// a `tick` grid ([`mark`]); `None` while the daily-loss rule is off.
    #[must_use]
    pub fn marks<'a>(
        &self,
        at: impl Into<RouteAsset<'a>>,
        basis: &MarkBasis,
        tick: Decimal,
    ) -> Option<LockMarks> {
        let at = at.into();
        let rules = self.day.as_ref().map_or(&self.wanted, |day| &day.rules);
        let empty = RouteDay::default();
        let ledger = (self.day.as_ref())
            .and_then(|day| day.kept.ledger(at))
            .unwrap_or(&empty);
        mark::of(
            at.route.id(),
            rules.for_asset(at.asset),
            ledger,
            basis,
            tick,
        )
    }

    /// The day to save, once after each change.
    pub fn take_changed(&mut self) -> Option<LockDay> {
        std::mem::take(&mut self.changed)
            .then(|| self.day.as_ref().map(Today::saved))
            .flatten()
    }

    /// Whether the record alone is to be saved, once: the day file holds
    /// nothing of when a close stood, and one written with nothing new could
    /// go over what another window saved there.
    pub(super) fn take_stood_later(&mut self, at_exit: bool) -> bool {
        let due = self.stood_later && (self.set_back || at_exit);
        self.set_back = false;
        self.stood_later &= !due;
        due
    }

    /// The day kept now, all of it: what its record holds.
    #[must_use]
    pub fn kept_day(&self) -> Option<&KeptDay> {
        self.day.as_ref().map(|day| &day.kept)
    }

    /// The trader's edit: `rules` become the rules wanted, today's too while
    /// the day is quiet and no position is held, else from the next session
    /// date (`edit.rs`).
    ///
    /// # Errors
    ///
    /// A number the rules cannot hold, named; nothing changed.
    pub fn set_rules(&mut self, rules: LockRules) -> Result<(), PaperError> {
        self.set_rules_by(rules, Actor::Trader)
    }

    /// Why today's earlier losses and locks may be missing.
    fn day_unread(&self) -> Option<String> {
        let lost = self.day_is_lost() || self.day.as_ref().is_some_and(|day| day.kept.lost());
        (self.files.unread(self.day_is_pending()))
            .or_else(|| lost.then(|| LOST_DAY.to_owned()))
            .or_else(|| self.day_lacks_a_file().then(|| self.files.faults())?)
    }

    /// [`Self::set_rules`] by `actor`: an agent's set that loosens today's
    /// rules ([`LockRules::loosens`]) waits for the next session date even
    /// on a quiet day; its tightening, and anything the trader sets, goes
    /// as the trader's edit does.
    ///
    /// The wait is saved with the day ([`store`]), so a restart on the same
    /// quiet day adopts nothing either.
    ///
    /// # Errors
    ///
    /// A number the rules cannot hold, named, or an agent's loosening
    /// before the host told a date in this run, which would start the first
    /// day under it - or, over a day the store had from an earlier date,
    /// the new one; or an agent's set while nobody can tell which rules it
    /// would replace; nothing changed.
    pub fn set_rules_by(&mut self, rules: LockRules, actor: Actor) -> Result<(), PaperError> {
        rules.validate()?;
        let agent = actor == Actor::Agent;
        let saved = self.day.as_ref();
        if agent
            && !self.dated
            && (rules.loosens(&self.wanted) || saved.is_some_and(|day| rules.loosens(&day.rules)))
        {
            return Err(PaperError::refused(
                "no session date is told yet - an agent's loosening waits for one",
            ));
        }
        if agent && self.rules_unknown() {
            return Err(PaperError::refused(
                "the rules that stood cannot be read - only the trader replaces them",
            ));
        }
        if !agent {
            self.replace_other_lock();
            self.end_wait_on_record();
        }
        let Some(day) = &self.day else {
            return self.want(rules);
        };
        let wait = agent && rules.loosens(&day.rules);
        if self.wait != wait {
            self.wait = wait;
            self.changed = true;
        }
        self.want(rules)
    }

    /// `rules` become the rules wanted, today's too while an edit is. The
    /// same rules again are saved again while a file is behind.
    fn want(&mut self, rules: LockRules) -> Result<(), PaperError> {
        if self.replaces_unreadable() || self.wanted != rules || self.not_saved.any() {
            self.wanted = rules;
            self.rules_changed = true;
        }
        self.rule_the_day_by_hand();
        self.adopt_while_quiet();
        Ok(())
    }

    /// The rules wanted to save, once after each edit.
    pub fn take_rules_changed(&mut self) -> Option<LockRules> {
        std::mem::take(&mut self.rules_changed).then(|| self.wanted.clone())
    }
}

impl OrderGate for TradingLock {
    fn contract(&self) -> u32 {
        1
    }

    fn judge(&self, question: &Question<'_>) -> Result<Answer, Failure> {
        let at = RouteAsset {
            route: question.route,
            asset: question.asset,
        };
        Ok(match &question.ask {
            Ask::Standing => self.judge(at, None),
            Ask::Entry(entry) => self.judge(at, Some(entry)),
            Ask::LooserStop {
                entry,
                farthest,
                own,
            } => self.judge_stop(at, entry, *farthest, *own),
        })
    }
}

/// A breach as the mode says it.
fn said(mode: LockMode, refusal: LockRefusal) -> Answer {
    match mode {
        LockMode::Refuse => Answer::Refuse(refusal.into()),
        LockMode::Warn => Answer::Warn(refusal.into()),
    }
}

/// The stop rule an entry breaks: none, or one too far per contract.
fn stop_breach(rules: &LockRules, entry: &Entry) -> Option<LockRefusal> {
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
    pub fn tell(&self, now_ms: i64, date: CivilDate, time: ClockTime) {
        self.0.borrow_mut().tell(now_ms, date, time);
    }

    /// [`TradingLock::record_close`].
    pub fn record_close<'a>(&self, at: impl Into<RouteAsset<'a>>, trade: &ClosedTrade) {
        self.0.borrow_mut().record_close(at, trade);
    }

    /// Count points no round trip carries (an unattributed broker close): never the losing run.
    pub fn record_unattributed<'a>(&self, at: impl Into<RouteAsset<'a>>, points: Decimal) {
        (self.0.borrow_mut()).count_on(at.into(), Counted::Points(points));
    }

    /// The lock's word on `ask`; while one that should be on has none, a refusal
    /// that says why (`required.rs`).
    fn ask(&self, at: RouteAsset<'_>, ask: Ask) -> Answer {
        let RouteAsset { route, asset } = at;
        let question = Question { route, asset, ask };
        self.0.borrow().answer(&question)
    }

    /// [`TradingLock::judge`], through the [`OrderGate`].
    #[must_use]
    pub fn judge<'a>(&self, at: impl Into<RouteAsset<'a>>, entry: Option<&Entry>) -> Answer {
        self.ask(at.into(), entry.copied().map_or(Ask::Standing, Ask::Entry))
    }

    /// [`TradingLock::judge_stop`], through the [`OrderGate`].
    #[must_use]
    pub fn judge_stop<'a>(
        &self,
        at: impl Into<RouteAsset<'a>>,
        entry: &Entry,
        farthest: Option<Decimal>,
        own: Decimal,
    ) -> Answer {
        let ask = Ask::LooserStop {
            entry: *entry,
            farthest,
            own,
        };
        self.ask(at.into(), ask)
    }

    /// [`TradingLock::report`].
    #[must_use]
    pub fn report(&self) -> LockReport {
        self.0.borrow().report()
    }

    /// [`TradingLock::edit_report`].
    #[must_use]
    pub fn edit_report(&self) -> LockReport {
        self.0.borrow().edit_report()
    }

    /// [`TradingLock::marks`].
    #[must_use]
    pub fn marks<'a>(
        &self,
        at: impl Into<RouteAsset<'a>>,
        basis: &MarkBasis,
        tick: Decimal,
    ) -> Option<LockMarks> {
        self.0.borrow().marks(at, basis, tick)
    }

    /// [`TradingLock::lock_now`].
    ///
    /// # Errors
    ///
    /// No session date is told yet.
    pub fn lock_now(&self, at: RouteAsset<'_>) -> Result<(), PaperError> {
        self.0.borrow_mut().lock_now(at)
    }

    /// [`TradingLock::pause_now`].
    ///
    /// # Errors
    ///
    /// No session date is told yet.
    pub fn pause_now(&self, at: RouteAsset<'_>, minutes: u16) -> Result<(), PaperError> {
        self.0.borrow_mut().pause_now(at, minutes)
    }

    /// Do what a trader's yes to a lock's question does, on `at`.
    ///
    /// # Errors
    ///
    /// No session date is told yet.
    pub fn tighten(&self, at: RouteAsset<'_>, what: Tighten) -> Result<(), PaperError> {
        match what {
            Tighten::Pause { minutes } => self.pause_now(at, minutes),
            Tighten::LockDay => self.lock_now(at),
        }
    }

    /// [`TradingLock::trip_day`].
    ///
    /// # Errors
    ///
    /// No session date is told yet.
    pub fn trip_day(&self) -> Result<(), PaperError> {
        self.0.borrow_mut().trip_day()
    }

    /// [`TradingLock::tripped_today`].
    #[must_use]
    pub fn tripped_today(&self) -> bool {
        self.0.borrow().tripped_today()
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
    pub fn set_rules(&self, rules: LockRules) -> Result<(), PaperError> {
        self.0.borrow_mut().set_rules(rules)
    }

    /// [`TradingLock::mode`].
    #[must_use]
    pub fn mode(&self, asset: &str) -> LockMode {
        self.0.borrow().mode(asset)
    }

    /// [`TradingLock::set_rules_by`].
    ///
    /// # Errors
    ///
    /// A number the rules cannot hold, or an agent's loosening before any
    /// date was told.
    pub fn set_rules_by(&self, rules: LockRules, actor: Actor) -> Result<(), PaperError> {
        self.0.borrow_mut().set_rules_by(rules, actor)
    }

    /// [`TradingLock::rules_file`].
    #[must_use]
    pub fn rules_file(&self) -> LockRulesState {
        self.0.borrow().rules_file().clone()
    }

    /// Whether a file of the lock did not read or could not be written, or no
    /// entry goes for want of its answer, or a section judges nothing of its family,
    /// or a close from before a restart was not confirmed.
    #[must_use]
    pub fn files_fault(&self) -> bool {
        let lock = self.0.borrow();
        lock.rules_file != LockRulesState::Read
            || lock.not_saved.any()
            || lock.files.fault()
            || lock.no_answer().is_some()
            || lock.unconfirmed_closes().next().is_some()
            || lock.moved_sections().next().is_some()
    }

    /// [`TradingLock::restorable`].
    #[must_use]
    pub fn restorable(&self) -> Option<LockRules> {
        self.0.borrow().restorable().cloned()
    }

    /// [`TradingLock::restore_last_good`].
    ///
    /// # Errors
    ///
    /// The file reads, no copy is kept, or the set is refused.
    pub fn restore_last_good(&self, actor: Actor) -> Result<(), PaperError> {
        self.0.borrow_mut().restore_last_good(actor)
    }

    /// Whether the rules wanted are an agent's loosening waiting for the
    /// next session date.
    #[must_use]
    pub fn agent_loosening_waits(&self) -> bool {
        self.0.borrow().wait
    }

    /// [`TradingLock::take_rules_changed`].
    #[must_use]
    pub fn take_rules_changed(&self) -> Option<LockRules> {
        self.0.borrow_mut().take_rules_changed()
    }

    /// [`TradingLock::check_flatten`].
    pub fn check_flatten<'a>(&self, at: impl Into<RouteAsset<'a>>) -> Option<String> {
        self.0.borrow_mut().check_flatten(at)
    }

    /// [`TradingLock::flatten_due`].
    #[must_use]
    pub fn flatten_due<'a>(&self, at: impl Into<RouteAsset<'a>>) -> Option<i64> {
        self.0.borrow().flatten_due(at)
    }

    /// [`TradingLock::closes`].
    #[must_use]
    pub fn closes<'a>(&self, at: impl Into<RouteAsset<'a>>) -> bool {
        self.0.borrow().closes(at)
    }

    /// [`TradingLock::claim_flatten`].
    pub fn claim_flatten<'a>(&self, at: impl Into<RouteAsset<'a>>) -> bool {
        self.0.borrow_mut().claim_flatten(at)
    }

    /// [`TradingLock::unclaim_flatten`].
    pub fn unclaim_flatten(&self, at: RouteAsset<'_>) -> bool {
        self.0.borrow_mut().unclaim_flatten(at)
    }

    /// Whose `at`'s due flatten is; `None` once it was sent.
    #[must_use]
    pub fn due_account(&self, at: RouteAsset<'_>) -> Option<DueAccount> {
        self.0.borrow().due_accounts.get(&at.key()).cloned()
    }

    /// Keep whose `at`'s due flatten is.
    pub fn keep_due_account(&self, at: RouteAsset<'_>, due: DueAccount) {
        self.0.borrow_mut().due_accounts.insert(at.key(), due);
    }

    /// Whether the broker, `reads` states in, sent none since its link was
    /// last `down`.
    pub fn unread(&self, reads: u64, down: bool) -> bool {
        let mut lock = self.0.borrow_mut();
        if down {
            lock.unread_at = Some(reads);
        }
        lock.unread_at == Some(reads)
    }

    /// [`TradingLock::followed_close`].
    #[must_use]
    pub fn followed_close(&self, route: Route) -> Option<FollowedClose> {
        self.0.borrow().followed_close(route)
    }

    /// [`TradingLock::follow_close`].
    pub fn follow_close(&self, route: Route, close: Option<FollowedClose>) {
        self.0.borrow_mut().follow_close(route, close);
    }

    /// Whether `other` is this same lock.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// A new seat for one account's open result.
    #[must_use]
    pub fn seat(&self) -> LockSeat {
        let mut lock = self.0.borrow_mut();
        lock.seats += 1;
        let id = lock.seats;
        lock.live.insert(id);
        LockSeat {
            handle: self.clone(),
            id,
            asset: String::new(),
            flattened_for: Cell::new(None),
        }
    }
}

/// One account's place at the lock: the open points it last told, counted
/// in its route's day until it tells again or the seat is dropped.
#[derive(Debug)]
pub struct LockSeat {
    handle: LockHandle,
    id: u64,
    /// The asset the account trades ([`RouteAsset`]); empty until told.
    asset: String,
    /// The auto-flatten the account already sent its flatten for, by when it
    /// fired (`account/auto_flatten.rs`): another lock's may fire at that very
    /// time, as a recording played again does.
    pub(crate) flattened_for: Cell<Option<i64>>,
}

impl LockSeat {
    /// The asset the account at this seat trades.
    #[must_use]
    pub fn asset(&self) -> &str {
        &self.asset
    }

    /// The account trades `asset` now.
    pub fn set_asset(&mut self, asset: &str) {
        asset.clone_into(&mut self.asset);
    }

    /// The lock this seat is at.
    #[must_use]
    pub fn handle(&self) -> &LockHandle {
        &self.handle
    }

    /// This account's open points now on `at`; `None` while it holds
    /// nothing it can price.
    /// `points` is `None` only while the account knows it is flat.
    pub fn tell_open<'a>(&self, at: impl Into<RouteAsset<'a>>, points: Option<Decimal>) {
        let key = at.into().key();
        let mut lock = self.handle.0.borrow_mut();
        lock.told.insert(self.id, key.clone());
        match points {
            Some(points) => lock.open.insert(self.id, (key, points)),
            None => lock.open.remove(&self.id),
        };
    }
}

impl Drop for LockSeat {
    fn drop(&mut self) {
        // Never panic in a drop. A lock borrowed elsewhere at that instant
        // keeps the seat's last figure, counting a loss that is gone: the
        // tight side, never the loose one.
        if let Ok(mut lock) = self.handle.0.try_borrow_mut() {
            lock.open.remove(&self.id);
            lock.live.remove(&self.id);
            lock.told.remove(&self.id);
        }
    }
}
