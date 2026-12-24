//! The lock as a caller reads it: the rules, and each route and asset's day.

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use std::collections::{BTreeMap, BTreeSet};

use super::{
    Flattened, LockDay, LockRefusal, LockRule, LockRules, LockRulesState, ROUTES, RouteAsset,
    RouteDay, budget, fmt,
};

/// The rules in force, what they make of each route's day, and the rules
/// the next session date starts with when the trader changed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockReport {
    /// `YYYY-MM-DD`; `None` until the host first told the date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_date: Option<String>,
    /// The rules judging today's entries, mode included.
    pub rules: LockRules,
    /// The rules wanted, when they differ from today's: they take effect at
    /// the next session date, never today.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_rules: Option<LockRules>,
    /// When an edit made now takes effect; a set's answer names it for its
    /// own rules (an agent's loosening waits).
    pub edit_takes_effect: EditTakesEffect,
    /// SIM, DEMO and REAL, in that order: a row per asset traded or shown
    /// there, a locked one first; the route's own row without one.
    pub routes: Vec<RouteLockView>,
    /// Whether the trader's rules file read; while `unreadable` every rule
    /// is off but a saved day's (see `rules`).
    pub rules_file: LockRulesState,
    /// The rules as the trader set them, without the sections a family was
    /// given (`family.rs`): what an edit starts from. Off the wire.
    #[serde(skip)]
    pub(super) own: LockRules,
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

impl LockReport {
    /// The rules the next session date starts with, as the trader set them:
    /// the edited ones, or today's.
    #[must_use]
    pub fn wanted(&self) -> &LockRules {
        &self.own
    }
}

pub(super) fn of(
    wanted: &LockRules,
    day: Option<&LockDay>,
    today: bool,
    now_ms: i64,
    told: &BTreeMap<u64, String>,
    open: &dyn Fn(RouteAsset<'_>) -> Decimal,
) -> LockReport {
    let rules = day.map_or(wanted, |day| &day.rules);
    let empty = RouteDay::default();
    let keys = (day.into_iter().flat_map(|day| day.routes.keys())).chain(told.values());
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
                let ledger = day.and_then(|day| day.ledger(at)).unwrap_or(&empty);
                let breach = day.and_then(|day| day.breach(at, rules, now_ms));
                route_view(at, rules, ledger, breach, now_ms, open(at))
            })
            .collect();
        if rows.is_empty() {
            let at = RouteAsset::from(route);
            rows.push(route_view(at, rules, &empty, None, now_ms, open(at)));
        }
        // A locked row first: a reader taking the route's first row sees
        // the lock if any asset of it stands under one.
        rows.sort_by_key(|row| !row.locked);
        routes.extend(rows);
    }
    LockReport {
        session_date: day.map(|day| day.session_date.clone()),
        rules: rules.clone(),
        next_rules: (wanted != rules).then(|| wanted.clone()),
        edit_takes_effect: if today {
            EditTakesEffect::Today
        } else {
            EditTakesEffect::NextSession
        },
        routes,
        rules_file: LockRulesState::Read,
        own: wanted.clone(),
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
    }
}
