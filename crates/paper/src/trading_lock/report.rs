//! The lock as a caller reads it: the rules, and each route's day.

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use crate::route::Route;

use super::{
    Flattened, LockDay, LockRule, LockRules, LockRulesState, ROUTES, RouteDay, budget, fmt,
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
    /// When an edit made now takes effect. A read names it for an edit
    /// that is not an agent's loosening (which waits for the next session
    /// date, or before any date is told is refused); a set's answer names
    /// it for that set's own rules.
    pub edit_takes_effect: EditTakesEffect,
    /// SIM, DEMO and REAL, in that order.
    pub routes: Vec<RouteLockView>,
    /// Whether the trader's rules file read. While it is `unreadable`
    /// every rule is off, except the rules a day saved before the file
    /// broke still stands under (see `rules`): the reason, and whether the
    /// last rules that read can be restored.
    pub rules_file: LockRulesState,
}

/// One route's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RouteLockView {
    /// `sim`, `demo` or `real`.
    pub route: String,
    /// Today's result in points times contracts, as the journal counts it.
    pub result_points: String,
    /// The open positions' result on the route now, as their accounts told
    /// it; `0` while flat.
    pub open_points: String,
    /// The loss the daily limit counts, by its basis, open positions
    /// included.
    pub loss_points: String,
    /// What is left before the daily limit, open positions included; `None`
    /// while that rule is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_left_points: Option<String>,
    /// The cap on the position an entry may leave (open, working and in
    /// flight included), by the max size and what is left of the day's
    /// limit: `0` while entries stop, `None` while no size rule stands and
    /// nothing stops them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_allowed_now: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_left_ms: Option<i64>,
    /// Whether a rule stands against every entry now: refused in `refuse`
    /// mode, warned in `warn` mode.
    pub locked: bool,
    /// The rule that stands, while one does: the day loss limit outranks a
    /// pause running beside it. Null for the cutoff, which `why` names.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "v1_rule")]
    pub rule: Option<LockRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Losing closes in a row, as the pause rule counts them.
    pub losing_streak: u32,
    /// The day's loss, open positions included, at which the auto-flatten
    /// fires; `None` while it cannot fire.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_flatten_at_points: Option<String>,
    /// The auto-flatten, once it fired this session date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_flattened: Option<Flattened>,
}

/// The rule as the v1 wire names it: the cutoff is not in its union.
fn v1_rule<S: serde::Serializer>(rule: &Option<LockRule>, wire: S) -> Result<S::Ok, S::Error> {
    rule.filter(|rule| *rule != LockRule::Cutoff)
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
    /// The rules the next session date starts with: the edited ones, or
    /// today's.
    #[must_use]
    pub fn wanted(&self) -> &LockRules {
        self.next_rules.as_ref().unwrap_or(&self.rules)
    }
}

pub(super) fn of(
    wanted: &LockRules,
    day: Option<&LockDay>,
    today: bool,
    now_ms: i64,
    open: &dyn Fn(Route) -> Decimal,
) -> LockReport {
    let rules = day.map_or(wanted, |day| &day.rules);
    let empty = RouteDay::default();
    let routes = ROUTES
        .iter()
        .map(|route| {
            let ledger = day
                .and_then(|day| day.routes.get(route.id()))
                .unwrap_or(&empty);
            route_view(route.id(), rules, ledger, now_ms, open(*route))
        })
        .collect();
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
    }
}

fn route_view(
    route: &str,
    rules: &LockRules,
    ledger: &RouteDay,
    now_ms: i64,
    open: Decimal,
) -> RouteLockView {
    let loss = &rules.daily_loss;
    let counted = ledger.loss_with_open(loss.basis, open);
    let left = budget::remaining(rules, ledger, open);
    let breach =
        (ledger.day_breach(rules, now_ms)).or_else(|| budget::standing(rules, ledger, open));
    let why = breach.as_ref().map(|breach| breach.sentence.clone());
    let size_allowed_now = if why.is_some() {
        Some(fmt(Decimal::ZERO))
    } else {
        budget::allowed_size(rules, left).map(fmt)
    };
    let flattens = loss.enabled && rules.auto_flatten.enabled && ledger.flattened.is_none();
    RouteLockView {
        route: route.to_owned(),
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
