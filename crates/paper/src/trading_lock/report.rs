//! The lock as a caller reads it: the rules, and each route's day.

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use super::{LockDay, LockRule, LockRules, ROUTES, RouteDay, fmt};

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
    /// SIM, DEMO and REAL, in that order.
    pub routes: Vec<RouteLockView>,
}

/// One route's day.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RouteLockView {
    /// `sim`, `demo` or `real`.
    pub route: String,
    /// Today's result in points times contracts, as the journal counts it.
    pub result_points: String,
    /// The loss the daily limit counts, by its basis.
    pub loss_points: String,
    /// What is left before the daily limit; `None` while that rule is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget_left_points: Option<String>,
    /// The cap on the position an entry may leave (open, working and in
    /// flight included): `0` while entries stop, `None` while no size rule
    /// stands and nothing stops them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_allowed_now: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause_left_ms: Option<i64>,
    /// Whether a rule stands against every entry now: refused in `refuse`
    /// mode, warned in `warn` mode.
    pub locked: bool,
    /// The rule that stands, while one does: the day loss limit outranks a
    /// pause running beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<LockRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Losing closes in a row, as the pause rule counts them.
    pub losing_streak: u32,
}

impl LockReport {
    /// The rules the next session date starts with: the edited ones, or
    /// today's.
    #[must_use]
    pub fn wanted(&self) -> &LockRules {
        self.next_rules.as_ref().unwrap_or(&self.rules)
    }
}

pub(super) fn of(wanted: &LockRules, day: Option<&LockDay>, now_ms: i64) -> LockReport {
    let rules = day.map_or(wanted, |day| &day.rules);
    let empty = RouteDay::default();
    let routes = ROUTES
        .iter()
        .map(|route| {
            let ledger = day
                .and_then(|day| day.routes.get(route.id()))
                .unwrap_or(&empty);
            route_view(route.id(), rules, ledger, now_ms)
        })
        .collect();
    LockReport {
        session_date: day.map(|day| day.session_date.clone()),
        rules: rules.clone(),
        next_rules: (wanted != rules).then(|| wanted.clone()),
        routes,
    }
}

fn route_view(route: &str, rules: &LockRules, ledger: &RouteDay, now_ms: i64) -> RouteLockView {
    let loss = &rules.daily_loss;
    let counted = ledger.loss_points(loss.basis);
    let breach = ledger.day_breach(rules, now_ms);
    let why = breach.as_ref().map(|breach| breach.sentence.clone());
    let size_allowed_now = if why.is_some() {
        Some(fmt(Decimal::ZERO))
    } else {
        (rules.max_size.enabled).then(|| fmt(rules.max_size.contracts))
    };
    RouteLockView {
        route: route.to_owned(),
        result_points: fmt(ledger.net_points),
        loss_points: fmt(counted),
        budget_left_points: (loss.enabled)
            .then(|| fmt((loss.limit_points - counted).max(Decimal::ZERO))),
        size_allowed_now,
        pause_left_ms: ledger.pause_left_ms(now_ms),
        locked: why.is_some(),
        rule: breach.map(|breach| breach.rule),
        why,
        losing_streak: ledger.losing_streak,
    }
}
