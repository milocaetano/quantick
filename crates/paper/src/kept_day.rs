//! The session day as quantick keeps it, whatever rules judge it: which date
//! it is, each route's result and losing run, and what locks it, the kill
//! switch included.
//!
//! Contract: the trading lock's rules read the day and ask it to lock or to
//! pause ([`KeptDay::lock`], [`KeptDay::pause`]); they keep no copy, and this
//! module knows none of them. A lock is never lifted: only a new date starts
//! without it. SIM, DEMO and REAL are kept apart, by route and asset
//! ([`RouteAsset`]). Pure: told the time, reads no clock.

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_trading::{ClosedTrade, Positions};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::route::Route;

/// A route and the asset traded on it: one day ledger, judged by that
/// asset's rules. The asset is the market key market settings use (`WIN` for
/// every WIN contract). An empty asset is the route's own ledger, what an
/// account told no asset trades on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RouteAsset<'a> {
    pub route: Route,
    pub asset: &'a str,
}

impl From<Route> for RouteAsset<'static> {
    fn from(route: Route) -> Self {
        Self { route, asset: "" }
    }
}

impl RouteAsset<'_> {
    /// The day's key for this ledger: `real:WIN`, or the bare route id.
    #[must_use]
    pub fn key(self) -> String {
        match self.asset {
            "" => self.route.id().to_owned(),
            asset => format!("{}:{asset}", self.route.id()),
        }
    }

    /// The asset a day's key names; empty for a bare route id.
    #[must_use]
    pub fn asset_of(key: &str) -> &str {
        key.split_once(':').map_or("", |(_, asset)| asset)
    }
}

/// One route's ledger for the day, fed only by closes the account journals.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RouteDay {
    /// The day's result: every close's `pnl_points`, summed.
    pub net_points: Decimal,
    /// Every losing close's `pnl_points`, as a positive sum.
    pub gross_loss_points: Decimal,
    /// The best the result has been; zero before any gain.
    pub best_points: Decimal,
    /// Losing positions in a row since the last win or pause.
    pub losing_streak: u32,
    /// Entries pause until then, while a losing run's pause stands.
    pub pause_until_ms: Option<i64>,
    /// The daily loss sentence, once the limit was reached: entries stay
    /// locked for the rest of the session date.
    pub locked: Option<String>,
    /// The auto-flatten, once it fired: entries stay locked for the rest of
    /// the session date, and it never fires again that date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flattened: Option<Flattened>,
    /// The cutoff's sentence, once it tripped: entries stay locked for the
    /// rest of the session date, whatever closes later.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cutoff: Option<String>,
    /// The trader locked entries for the rest of the session date
    /// (`TradingLock::lock_now`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual: bool,
    /// The position the last close belonged to, so a partial exit counts
    /// with the rest of its position, not as a losing close of its own.
    last: Option<PositionMark>,
}

/// When the auto-flatten fired and the loss it fired at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Flattened {
    pub at_ms: i64,
    /// The day's loss, open positions included, as the limit's basis counts it.
    #[schemars(with = "String")]
    pub loss_points: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionMark {
    opened_ms: i64,
    long: bool,
    pnl_points: Decimal,
    /// The losing run before this position, so each partial recounts the
    /// run from the position's whole result so far.
    streak_before: u32,
    /// A pause already answered its loss; its later partials start nothing.
    spent: bool,
}

/// What locks one route's day until the next session date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayLock {
    /// The daily loss limit, with its sentence.
    DailyLoss(String),
    AutoFlatten(Flattened),
    /// The cutoff, with its sentence.
    Cutoff(String),
    /// The trader's own.
    Manual,
}

impl RouteDay {
    /// The result so far of the position the last close belonged to; zero
    /// before any close.
    #[must_use]
    pub fn last_points(&self) -> Decimal {
        self.last
            .as_ref()
            .map_or(Decimal::ZERO, |last| last.pnl_points)
    }

    fn count_points(&mut self, pnl: Decimal) {
        self.net_points += pnl;
        if pnl < Decimal::ZERO {
            self.gross_loss_points -= pnl;
        }
        self.best_points = self.best_points.max(self.net_points);
    }

    /// Fold the close into its position, and the position into the run: a
    /// position whose result so far is a loss extends the run it followed,
    /// any other ends it.
    fn count_streak(&mut self, trade: &ClosedTrade) {
        let long = trade.side == Side::Buy;
        let same = (self.last.as_ref())
            .is_some_and(|last| last.opened_ms == trade.opened_ms && last.long == long);
        if !same {
            self.last = Some(PositionMark {
                opened_ms: trade.opened_ms,
                long,
                pnl_points: Decimal::ZERO,
                streak_before: self.losing_streak,
                spent: false,
            });
        }
        let Some(last) = &mut self.last else {
            return;
        };
        last.pnl_points += trade.pnl_points;
        // The day reads the result before fees; a spent position adds nothing.
        let run = Positions::losing_run_after(last.streak_before, last.pnl_points);
        self.losing_streak = if last.spent {
            run.min(last.streak_before)
        } else {
            run
        };
    }

    /// Set `lock`, unless one of its kind stands; whether it was set.
    fn lock(&mut self, lock: DayLock) -> bool {
        match lock {
            DayLock::DailyLoss(why) => set_once(&mut self.locked, why),
            DayLock::AutoFlatten(fired) => set_once(&mut self.flattened, fired),
            DayLock::Cutoff(why) => set_once(&mut self.cutoff, why),
            DayLock::Manual => !std::mem::replace(&mut self.manual, true),
        }
    }

    /// Whatever stands against entries on `other` stands here too.
    fn keep_locks_of(&mut self, other: Self) {
        self.pause_until_ms = self.pause_until_ms.max(other.pause_until_ms);
        self.locked = self.locked.take().or(other.locked);
        self.flattened = self.flattened.take().or(other.flattened);
        self.cutoff = self.cutoff.take().or(other.cutoff);
        self.manual |= other.manual;
    }
}

fn set_once<T>(place: &mut Option<T>, value: T) -> bool {
    let free = place.is_none();
    if free {
        *place = Some(value);
    }
    free
}

/// One session date. See the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptDay {
    session_date: String,
    routes: BTreeMap<String, RouteDay>,
    killed: bool,
}

impl KeptDay {
    /// The day `session_date` (`YYYY-MM-DD` in the display timezone), with
    /// nothing on it.
    #[must_use]
    pub const fn new(session_date: String) -> Self {
        Self::resume(session_date, BTreeMap::new(), false)
    }

    /// The day as it was saved.
    #[must_use]
    pub const fn resume(
        session_date: String,
        routes: BTreeMap<String, RouteDay>,
        killed: bool,
    ) -> Self {
        Self {
            session_date,
            routes,
            killed,
        }
    }

    #[must_use]
    pub fn session_date(&self) -> &str {
        &self.session_date
    }

    /// Each ledger by its key ([`RouteAsset::key`]). A bare route id is a
    /// ledger from before assets, whose locks stand for every asset.
    #[must_use]
    pub const fn routes(&self) -> &BTreeMap<String, RouteDay> {
        &self.routes
    }

    /// `at`'s own ledger.
    #[must_use]
    pub fn ledger(&self, at: RouteAsset<'_>) -> Option<&RouteDay> {
        self.routes.get(&at.key())
    }

    /// Whether the kill switch tripped on this date, whatever cleared it since.
    #[must_use]
    pub const fn killed(&self) -> bool {
        self.killed
    }

    /// Nothing happened yet on any route: no close, no fired auto-flatten,
    /// no losing run, no lock.
    #[must_use]
    pub fn quiet(&self) -> bool {
        self.routes
            .values()
            .all(|route| *route == RouteDay::default())
    }

    /// Count a close on the ledger `key` names, and answer the ledger. A
    /// partial exit is a close too, folded into its position.
    pub fn close(&mut self, key: &str, trade: &ClosedTrade) -> &RouteDay {
        let ledger = self.routes.entry(key.to_owned()).or_default();
        ledger.count_points(trade.pnl_points);
        ledger.count_streak(trade);
        ledger
    }

    /// Count points no round trip carries: never the losing run.
    pub fn points(&mut self, key: &str, points: Decimal) -> &RouteDay {
        let ledger = self.routes.entry(key.to_owned()).or_default();
        ledger.count_points(points);
        ledger
    }

    /// Lock the ledger `key` names for the rest of the date. The first lock
    /// of each kind stands; whether this one is new.
    pub fn lock(&mut self, key: &str, lock: DayLock) -> bool {
        self.routes.entry(key.to_owned()).or_default().lock(lock)
    }

    /// Pause entries on the ledger `key` names until `until_ms`. The pause
    /// answers the losing run, which starts over.
    pub fn pause(&mut self, key: &str, until_ms: i64) {
        let ledger = self.routes.entry(key.to_owned()).or_default();
        ledger.pause_until_ms = Some(until_ms);
        ledger.losing_streak = 0;
        if let Some(last) = &mut ledger.last {
            last.streak_before = 0;
            last.spent = true;
        }
    }

    /// The kill switch tripped: it locks every route and asset for the rest
    /// of the date. Whether it had not tripped before.
    pub const fn kill(&mut self) -> bool {
        !std::mem::replace(&mut self.killed, true)
    }

    /// Every lock and pause of `other` stands here too; its results are not
    /// counted.
    pub fn keep_locks_of(&mut self, other: Self) {
        for (key, ledger) in other.routes {
            self.routes.entry(key).or_default().keep_locks_of(ledger);
        }
        self.killed |= other.killed;
    }
}
