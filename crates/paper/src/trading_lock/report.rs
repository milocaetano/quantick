//! The lock as a caller reads it: the rules, and each route and asset's day.

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use std::collections::{BTreeMap, BTreeSet};

use super::{
    ClockTime, Flattened, LockHandle, LockMode, LockRefusal, LockRule, LockRules, LockRulesState,
    MovedSection, NotSaved, ROUTES, RouteAsset, RouteDay, Today, budget, fmt,
};

use super::moved::Moves;
use crate::kept_day::DayClose;
use crate::order_gate::NoAnswer;
use crate::plugin_api::top_bar::{Day, RouteToday};
use quantick_engine::display::display_decimal;

// Its docs are published in `trade.lock.set`'s descriptor, which is near its
// size limit.
/// The rules and each route's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockReport {
    /// `YYYY-MM-DD`; `None` until the host first told the date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_date: Option<String>,
    /// A recording's own day, not the live one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replay: bool,
    /// The rules judging today's entries, mode included.
    pub rules: LockRules,
    /// The rules wanted from the next session date, when not today's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_rules: Option<LockRules>,
    /// When an edit made now takes effect; a set's answer names it for its
    /// own rules.
    pub edit_takes_effect: EditTakesEffect,
    /// SIM, DEMO and REAL, in that order: a row per asset traded or shown
    /// there, a locked one first; the route's own row without one.
    pub routes: Vec<RouteLockView>,
    /// Whether the trader's rules file read.
    pub rules_file: LockRulesState,
    /// Refused writes.
    #[serde(default, skip_serializing_if = "NotSaved::none")]
    pub not_saved: NotSaved,
    /// Unread day: locks may be missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_unread: Option<String>,
    // Its two files differ, or one did not read: the stricter answer stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_disagreement: Option<String>,
    // Every row says it in `why`, which is what the wire carries.
    #[serde(skip)]
    pub no_answer: Option<NoAnswer>,
    // `trade.lock.read` lists them beside this.
    #[serde(skip)]
    pub unconfirmed_closes: Vec<String>,
    #[serde(skip)]
    pub moved_sections: Vec<MovedSection>,
}

/// One route's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RouteLockView {
    /// `sim`, `demo` or `real`.
    pub route: String,
    /// The asset; absent on the route's own row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// Locked by the trader (`trade.lock.lock_now`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
    /// Today's result in points times contracts, as the journal counts it.
    pub result_points: String,
    /// The open positions' result now; `0` while flat.
    pub open_points: String,
    /// The loss the daily limit counts, by its basis, open positions
    /// included.
    pub loss_points: String,
    /// What is left before the daily limit, open positions included; `None`
    /// while that rule is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_left_points: Option<String>,
    /// The largest position an entry may leave (working orders count):
    /// `0` while entries stop, `None` while nothing caps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_allowed_now: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_left_ms: Option<i64>,
    /// Whether a rule stands against every entry now.
    pub locked: bool,
    /// The rule that stands, while one does; null for those `why` alone
    /// names (the cutoff, the trader's lock).
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "v1_rule")]
    pub rule: Option<LockRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Losing closes in a row, as the pause rule counts them.
    pub losing_streak: u32,
    /// The loss at which the auto-flatten fires; `None` while it cannot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_flatten_at_points: Option<String>,
    /// The auto-flatten, once it fired this session date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_flattened: Option<Flattened>,
    // It refuses in warn mode too; `why` names the old name.
    #[serde(skip)]
    pub held_by_old_name: bool,
}

/// The rule as the v1 wire names it: the cutoff and the trader's lock are
/// not in its union.
fn v1_rule<S: serde::Serializer>(rule: &Option<LockRule>, wire: S) -> Result<S::Ok, S::Error> {
    rule.filter(|rule| !matches!(rule, LockRule::Cutoff | LockRule::Manual))
        .serialize(wire)
}

/// When an edit of the rules takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditTakesEffect {
    /// On `session_date` itself: nothing happened today yet (no close, no
    /// fired auto-flatten, no losing run) and no position is held, or no
    /// day was told yet.
    Today,
    /// At the next session date: today already has activity or a position
    /// is held. A set answers it too for its own rules while they wait as
    /// an agent's loosening.
    NextSession,
}

impl EditTakesEffect {
    pub(super) const fn of(quiet: bool) -> Self {
        if quiet {
            Self::Today
        } else {
            Self::NextSession
        }
    }
}

impl LockReport {
    /// The rules the next session date starts with: the edited ones, or
    /// today's.
    #[must_use]
    pub fn wanted(&self) -> &LockRules {
        self.next_rules.as_ref().unwrap_or(&self.rules)
    }

    /// What a lamp is told of the day on `route` (`sim`, `demo`, `real`) and
    /// `asset` (empty for the route's own row); `None` while every rule is off,
    /// today and for the next session, and nothing locks it.
    #[must_use]
    pub fn day_on(&self, route: &str, asset: &str) -> Option<Day> {
        let view = (self.routes.iter()).find(|view| {
            view.route == route && view.asset.as_deref().unwrap_or_default() == asset
        })?;
        let on = self.rules.any_on() || self.wanted().any_on();
        if !on && !view.locked && !view.manual {
            return None;
        }
        let rules = self.rules.for_asset(asset);
        let (loss, stop, pause) = (&rules.daily_loss, &rules.stop, &rules.pause);
        Some(Day {
            replay: self.replay,
            edited: self.next_rules.is_some(),
            edits_today: self.edit_takes_effect == EditTakesEffect::Today,
            warns: rules.mode == LockMode::Warn && !view.held_by_old_name,
            loss_limit: (loss.enabled).then(|| display_decimal(loss.limit_points)),
            loss_basis: loss.basis.words(),
            stop_limit: (stop.enabled).then(|| display_decimal(stop.max_points_per_contract)),
            pause: (pause.enabled).then_some((pause.after_losses, pause.minutes)),
            here: view.told(),
            routes: self.routes.iter().map(RouteLockView::told).collect(),
        })
    }
}

impl RouteLockView {
    fn told(&self) -> RouteToday {
        let route = self.route.to_uppercase();
        RouteToday {
            place: match &self.asset {
                Some(asset) => format!("{route} {asset}"),
                None => route,
            },
            result: self.result_points.clone(),
            loss: self.loss_points.clone(),
            loss_left: self.budget_left_points.clone(),
            size_allowed: self.size_allowed_now.clone(),
            losing_streak: self.losing_streak,
            pause_left_ms: self.pause_left_ms,
            locked: self.locked,
            rule: self.rule.map(LockRule::id),
            why: self.why.clone(),
        }
    }
}

/// One route and asset's day: a ledger with nothing on it is a day with
/// nothing on it, never one that is not known ([`DayUnknown`]). The route's own
/// ledger, whose lock stands for every asset, is not in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetDay {
    /// `YYYY-MM-DD`.
    pub session_date: String,
    pub ledger: RouteDay,
    /// Every close on `ledger`, oldest first, each with how it stood.
    pub closes: Result<Vec<DayClose>, DayUnknown>,
}

/// Why the day is not known.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DayUnknown {
    /// The host told no date in this run yet.
    #[error("today's date is not known yet")]
    NotTold,
    /// The saved day did not read, for this reason: losses may be missing.
    #[error("the saved day could not be read: {0}")]
    Unread(String),
    #[error("some of today's closes may be missing from the list")]
    ClosesMissing,
    /// They are on the route's own ledger, whose cutoff stands for every asset.
    #[error("some of today's closes named no asset")]
    ClosesUnnamed,
}

impl LockHandle {
    /// The time the host told last.
    pub(crate) fn told_ms(&self) -> Result<i64, DayUnknown> {
        let lock = self.0.borrow();
        lock.dated.then_some(lock.now_ms).ok_or(DayUnknown::NotTold)
    }

    /// The local time of day the host told last.
    ///
    /// # Errors
    ///
    /// No time was told yet.
    pub fn told_time(&self) -> Result<ClockTime, DayUnknown> {
        let lock = self.0.borrow();
        lock.dated.then_some(lock.time).ok_or(DayUnknown::NotTold)
    }

    /// `at`'s day as it stands.
    pub(crate) fn asset_day(&self, at: RouteAsset<'_>) -> Result<AssetDay, DayUnknown> {
        let lock = self.0.borrow();
        if let Some(why) = lock.day_unread() {
            return Err(DayUnknown::Unread(why));
        }
        let day = (lock.day.as_ref()).filter(|_| lock.dated);
        let day = day.ok_or(DayUnknown::NotTold)?;
        // A close that named no asset may be this one's.
        let unnamed = day.kept.closes(at.route.into());
        let closes = match day.kept.closes(at) {
            Some(closes) if !lock.files.may_miss_closes() => match unnamed {
                Some([]) => Ok(closes.to_vec()),
                Some(_) => Err(DayUnknown::ClosesUnnamed),
                None => Err(DayUnknown::ClosesMissing),
            },
            _ => Err(DayUnknown::ClosesMissing),
        };
        Ok(AssetDay {
            session_date: day.kept.session_date().to_owned(),
            ledger: day.kept.ledger(at).cloned().unwrap_or_default(),
            closes,
        })
    }
}

pub(super) fn of(
    wanted: &LockRules,
    day: Option<&Today>,
    moves: &Moves,
    now_ms: i64,
    told: &BTreeMap<u64, String>,
    refusal: Option<&str>,
    open: &dyn Fn(RouteAsset<'_>) -> Decimal,
) -> LockReport {
    let rules = day.map_or(wanted, |day| &day.rules);
    let empty = RouteDay::default();
    let keys = (day
        .into_iter()
        .flat_map(|day| day.kept.routes().map(|(key, _)| key)))
    .chain(told.values());
    let keys: BTreeSet<&str> = keys.map(String::as_str).collect();
    let mut routes = Vec::new();
    for route in ROUTES {
        // The route's assets, then its own row while it keeps a day from
        // before assets or has no asset yet.
        let prefix = format!("{}:", route.id());
        let assets = keys
            .iter()
            .filter_map(|key| key.strip_prefix(prefix.as_str()));
        let mut rows: Vec<RouteLockView> = assets
            .chain(keys.contains(route.id()).then_some(""))
            .map(|asset| {
                let at = RouteAsset { route, asset };
                let rules = rules.for_asset(asset);
                let ledger = day.and_then(|day| day.kept.ledger(at)).unwrap_or(&empty);
                let breach = day.and_then(|day| day.breach(at, rules, now_ms, open(at), moves));
                let old = breach.as_ref().is_some_and(|breach| breach.old);
                let pause = breach.as_ref().and_then(|breach| breach.lasts_ms);
                let breach = breach.map(|breach| breach.refusal);
                let mut row = route_view(at, rules, ledger, breach, now_ms, open(at));
                row.held_by_old_name = old;
                row.pause_left_ms = pause.filter(|_| old).or(row.pause_left_ms);
                row
            })
            .collect();
        if rows.is_empty() {
            let at = RouteAsset::from(route);
            rows.push(route_view(at, rules, &empty, None, now_ms, open(at)));
        }
        if let Some(why) = refusal {
            for row in &mut rows {
                row.locked = true;
                row.rule = None;
                row.why = Some(why.to_owned());
                row.size_allowed_now = Some(fmt(Decimal::ZERO));
            }
        }
        // A locked row first: a reader taking the route's first row sees
        // the lock if any asset of it stands under one.
        rows.sort_by_key(|row| !row.locked);
        routes.extend(rows);
    }
    LockReport {
        session_date: day.map(|day| day.kept.session_date().to_owned()),
        replay: false,
        rules: rules.clone(),
        next_rules: (wanted != rules).then(|| wanted.clone()),
        edit_takes_effect: EditTakesEffect::Today,
        routes,
        rules_file: LockRulesState::Read,
        not_saved: NotSaved::default(),
        day_unread: None,
        day_disagreement: None,
        no_answer: None,
        unconfirmed_closes: Vec::new(),
        moved_sections: Vec::new(),
    }
}

fn route_view(
    at: RouteAsset<'_>,
    rules: &LockRules,
    ledger: &RouteDay,
    breach: Option<LockRefusal>,
    now_ms: i64,
    open: Decimal,
) -> RouteLockView {
    let loss = &rules.daily_loss;
    let counted = ledger.loss_with_open(loss.basis, open);
    let left = budget::remaining(rules, ledger, open);
    let breach = breach.or_else(|| budget::standing(rules, ledger, open));
    let why = breach.as_ref().map(|breach| breach.sentence.clone());
    let size_allowed_now = if why.is_some() {
        Some(fmt(Decimal::ZERO))
    } else {
        budget::allowed_size(rules, left).map(fmt)
    };
    let flattens = loss.enabled && rules.auto_flatten.enabled && ledger.flattened.is_none();
    RouteLockView {
        route: at.route.id().to_owned(),
        asset: (!at.asset.is_empty()).then(|| at.asset.to_owned()),
        manual: ledger.manual,
        result_points: fmt(ledger.net_points),
        open_points: fmt(open),
        loss_points: fmt(counted),
        budget_left_points: left.map(|left| fmt(left.max(Decimal::ZERO))),
        size_allowed_now,
        pause_left_ms: ledger.pause_left_ms(now_ms),
        locked: why.is_some(),
        rule: breach.map(|breach| breach.rule),
        why,
        losing_streak: ledger.losing_streak,
        auto_flatten_at_points: flattens
            .then(|| fmt(loss.limit_points + rules.auto_flatten.overshoot_points)),
        auto_flattened: ledger.flattened.clone(),
        held_by_old_name: false,
    }
}
