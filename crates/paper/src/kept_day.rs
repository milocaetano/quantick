//! The session day as quantick keeps it, whatever rules judge it: which date
//! it is, each route's result, losing run and closes, and what locks it,
//! since when and why, the kill switch included.
//!
//! Contract: the trading lock's rules read the day and ask it to lock or to
//! pause ([`KeptDay::lock`], [`KeptDay::pause`]); they keep no copy, and this
//! module knows none of them. The trader's own pause ([`KeptDay::pause_asked`]) is
//! kept beside a rule's. A lock is never lifted: only a new date starts
//! without it. SIM, DEMO and REAL are kept apart, by route and asset
//! ([`RouteAsset`]). Pure: told the time, reads no clock and no file.
//!
//! It has a record of its own ([`KeptDay::to_text`]), written beside the day
//! file an older build reads (`trading_lock::store`). Two records of one
//! date that differ join as the stricter of each answer
//! ([`KeptDay::strictest`]).

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_engine::civil::{TzOffset, civil_utc, fmt_time_of_day, parse_time_of_day};
use quantick_trading::{ClosedTrade, InstrumentMoney, Positions};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::PaperError;
use crate::route::Route;

/// Bumped on a breaking change to the record; another version does not read.
/// A field a later build adds is no such change: it is skipped.
pub const RECORD_VERSION: u32 = 1;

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
    /// Entries pause until then: the end of the longest pause, a losing run's or
    /// one the trader asked for ([`KeptDay::pause_asked`]).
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
    /// The auto-flatten that fired, with its sentence.
    AutoFlatten(Flattened, String),
    /// The cutoff, with its sentence.
    Cutoff(String),
    /// The trader's own.
    Manual,
}

/// What a trader's own lock says.
pub(crate) const MANUAL_SENTENCE: &str =
    "you locked entries here for the rest of the day - no entries until tomorrow";

impl DayLock {
    fn why(&self) -> &str {
        match self {
            Self::DailyLoss(why) | Self::AutoFlatten(_, why) | Self::Cutoff(why) => why,
            Self::Manual => MANUAL_SENTENCE,
        }
    }
}

/// A time of day in the display timezone, written `HH:MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClockTime(u16);

impl ClockTime {
    /// `hour:minute`, both within a day.
    #[must_use]
    pub const fn hm(hour: u16, minute: u16) -> Self {
        Self(hour % 24 * 60 + minute % 60)
    }

    /// The time of day `timestamp_ms` falls on in `tz`.
    #[must_use]
    pub fn from_ms(timestamp_ms: i64, tz: TzOffset) -> Self {
        let (_, _, _, hour, minute, _) = civil_utc(timestamp_ms.saturating_add(tz.offset_ms()));
        // Both are below 60, so the casts cannot truncate.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Self::hm(hour as u16, minute as u16)
    }

    /// Minutes since midnight.
    #[must_use]
    pub const fn minutes(self) -> u16 {
        self.0
    }
}

impl std::fmt::Display for ClockTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&fmt_time_of_day(self.0))
    }
}

impl std::str::FromStr for ClockTime {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        (parse_time_of_day(text).map(Self))
            .ok_or_else(|| format!("'{text}' is not a time of day like 12:00"))
    }
}

impl TryFrom<String> for ClockTime {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<ClockTime> for String {
    fn from(time: ClockTime) -> Self {
        time.to_string()
    }
}

/// One close, or points no round trip carries, as the day counted it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayClose {
    /// When it was counted, in the time the host told: what the day's rules
    /// go by, not the venue's stamp.
    pub at_ms: i64,
    /// Signed, in points times contracts.
    pub points: Decimal,
    /// `None` only in a record from before it was kept.
    #[serde(default)]
    pub stood: Option<Stood>,
    /// The symbol closed; `None` when counted without saying it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// What a point of it was worth where the counting account knew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub money: Option<CloseMoney>,
}

/// One point of one contract, in money.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseMoney {
    pub point_value: Decimal,
    pub currency: String,
}

impl From<&InstrumentMoney> for CloseMoney {
    fn from(money: &InstrumentMoney) -> Self {
        Self {
            point_value: money.point_value,
            currency: money.currency.code().to_owned(),
        }
    }
}

/// Clear who `ours` were unless `theirs` says the same of each close: two
/// records that differ know neither.
fn unname(ours: &mut [DayClose], theirs: &[DayClose]) {
    fn told(close: &DayClose) -> (Decimal, &Option<String>, &Option<CloseMoney>) {
        (close.points, &close.symbol, &close.money)
    }
    if !ours.iter().map(told).eq(theirs.iter().map(told)) {
        for close in ours {
            (close.symbol, close.money) = (None, None);
        }
    }
}

/// From one close until the next, by what the day's rules went by: with the
/// day's result after each close, enough to tell what a rule on the time of
/// day saw, also when the clock or the time zone was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stood {
    /// The local time the close was counted at.
    pub from: ClockTime,
    /// The latest local time told before the next close.
    pub until: ClockTime,
    /// [`RouteDay::last_points`] after the close.
    pub position: Decimal,
}

/// The first lock that shut a ledger for the date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub since_ms: i64,
    pub why: String,
}

/// The lock's own close, sent or not, that the broker never showed done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseDue {
    pub symbol: String,
    /// The account the lock fired on, in words, where it was known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// How long, in told time, nothing was open there without a break, and
    /// the time told last.
    #[serde(skip)]
    pub flat: Option<(i64, i64)>,
}

/// One route's ledger and what its older file has no place for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct RouteRecord {
    /// A rule's lock or pause here refused entries instead of only warning.
    #[serde(default)]
    refuses: bool,
    /// Closes before the first of `closes` are missing: an older build
    /// counted them.
    #[serde(default)]
    partial: bool,
    ledger: RouteDay,
    /// The trader paused entries until then. It has no place in `ledger`, which an
    /// older build must read: that one pauses all the same, but in warn mode only
    /// warns.
    #[serde(default)]
    asked_pause_until_ms: Option<i64>,
    #[serde(default)]
    held: Option<Held>,
    #[serde(default)]
    closes_due: Vec<CloseDue>,
    #[serde(default)]
    closes: Vec<DayClose>,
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
            DayLock::AutoFlatten(fired, _) => set_once(&mut self.flattened, fired),
            DayLock::Cutoff(why) => set_once(&mut self.cutoff, why),
            DayLock::Manual => !std::mem::replace(&mut self.manual, true),
        }
    }

    /// Whether a rule, not the trader, locked or paused it on this date.
    const fn shut_by_rule(&self) -> bool {
        self.locked.is_some()
            || self.flattened.is_some()
            || self.cutoff.is_some()
            || self.pause_until_ms.is_some()
    }

    /// Whatever stands against entries on `other` stands here too.
    fn keep_locks_of(&mut self, other: Self) {
        self.pause_until_ms = self.pause_until_ms.max(other.pause_until_ms);
        self.locked = self.locked.take().or(other.locked);
        self.flattened = self.flattened.take().or(other.flattened);
        self.cutoff = self.cutoff.take().or(other.cutoff);
        self.manual |= other.manual;
    }

    /// Every loss and every gain so far, both positive.
    fn sums(&self) -> (Decimal, Decimal) {
        let gains = self.net_points + self.gross_loss_points;
        (self.gross_loss_points, gains)
    }

    /// The stricter of each figure, and every lock of both; of the losing
    /// runs, the longer.
    fn strictest(&mut self, other: Self) {
        self.losing_streak = self.losing_streak.max(other.losing_streak);
        if other.last_points() < self.last_points() {
            self.last.clone_from(&other.last);
        }
        self.net_points = self.net_points.min(other.net_points);
        self.gross_loss_points = self.gross_loss_points.max(other.gross_loss_points);
        self.best_points = self.best_points.max(other.best_points);
        self.keep_locks_of(other);
    }
}

impl RouteRecord {
    /// Count `points`, of the position `of` closed or of none.
    fn count(&mut self, points: Decimal, of: Option<&ClosedTrade>, now_ms: i64, time: ClockTime) {
        self.ledger.count_points(points);
        if let Some(trade) = of {
            self.ledger.count_streak(trade);
        }
        self.closes.push(DayClose {
            at_ms: now_ms,
            points,
            stood: Some(Stood {
                from: time,
                until: time,
                position: self.ledger.last_points(),
            }),
            symbol: None,
            money: None,
        });
    }

    /// Whether this ledger is `other`'s with later closes on it, as far as
    /// the closes known here tell.
    fn follows(&self, other: &Self) -> bool {
        let (now, before) = (self.ledger.sums(), other.ledger.sums());
        if now == before {
            // A close at zero belongs to a later position.
            let opened = |route: &Self| route.ledger.last.as_ref().map(|last| last.opened_ms);
            return opened(self) > opened(other);
        }
        if self.partial {
            return now.0 >= before.0 && now.1 >= before.1;
        }
        let mut sums = RouteDay::default();
        before == sums.sums()
            || self.closes.iter().any(|close| {
                sums.count_points(close.points);
                sums.sums() == before
            })
    }

    /// The stricter of two ledgers that differ. A later one's losing run
    /// stands: a longer one from before would pause sooner, and then miss the
    /// pause due now.
    fn strictest(&mut self, other: Self) {
        let run = |route: &Self| (route.ledger.losing_streak, route.ledger.last.clone());
        let later = if self.follows(&other) {
            Some(run(self))
        } else {
            other.follows(self).then(|| run(&other))
        };
        self.partial = true;
        self.ledger.strictest(other.ledger);
        if let Some((streak, last)) = later {
            self.ledger.losing_streak = streak;
            self.ledger.last = last;
        }
    }

    /// What stands against entries on `other` stands here too, the earliest
    /// lock first.
    fn keep_held_of(&mut self, other: &mut Self) {
        self.refuses |= other.refuses;
        self.asked_pause_until_ms = self.asked_pause_until_ms.max(other.asked_pause_until_ms);
        let held = self.held.take().into_iter().chain(other.held.take());
        self.held = held.min_by_key(|held| held.since_ms);
        for due in std::mem::take(&mut other.closes_due) {
            if !(self.closes_due.iter()).any(|ours| ours.symbol == due.symbol) {
                self.closes_due.push(due);
            }
        }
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptDay {
    session_date: String,
    #[serde(default)]
    killed: bool,
    #[serde(default)]
    killed_ms: Option<i64>,
    /// A file that may have held more closes, on any route, was lost.
    #[serde(default)]
    closes_lost: bool,
    /// The files that held some of this date were lost: what else happened on
    /// it, on any route, is not known.
    #[serde(default)]
    lost: bool,
    #[serde(default)]
    routes: BTreeMap<String, RouteRecord>,
}

/// [`KeptDay`] as its record holds it.
#[derive(Serialize, Deserialize)]
struct Record<D> {
    version: u32,
    day: D,
}

impl KeptDay {
    /// The day `session_date` (`YYYY-MM-DD` in the display timezone), with
    /// nothing on it.
    #[must_use]
    pub fn new(session_date: String) -> Self {
        Self::resume(session_date, BTreeMap::new(), false)
    }

    /// The day as the older file holds it: its closes are not known one by
    /// one, nor since when it is locked.
    #[must_use]
    pub fn resume(session_date: String, routes: BTreeMap<String, RouteDay>, killed: bool) -> Self {
        let routes = routes.into_iter().map(|(key, ledger)| {
            let partial = ledger != RouteDay::default();
            let record = RouteRecord {
                partial,
                ledger,
                ..RouteRecord::default()
            };
            (key, record)
        });
        Self {
            session_date,
            killed,
            killed_ms: None,
            closes_lost: false,
            lost: false,
            routes: routes.collect(),
        }
    }

    /// Note that a rule's lock or pause on each ledger refused entries where
    /// `refuses` says so of its key: the older file tells only by its rules.
    #[must_use]
    pub fn refusing(mut self, refuses: impl Fn(&str) -> bool) -> Self {
        for (key, route) in &mut self.routes {
            route.refuses |= route.ledger.shut_by_rule() && refuses(key);
        }
        self
    }

    /// The day `text` records.
    ///
    /// # Errors
    ///
    /// Why it does not read ([`PaperError::Unreadable`]).
    pub fn from_text(text: &str) -> Result<Self, PaperError> {
        let record: Record<Self> = toml::from_str(text).map_err(PaperError::unreadable)?;
        if record.version != RECORD_VERSION {
            return Err(PaperError::unreadable(format!(
                "day record version {}",
                record.version
            )));
        }
        Ok(record.day)
    }

    /// The day's record: all of it, what the older file has no place for too.
    ///
    /// # Errors
    ///
    /// The day cannot be written as text.
    pub fn to_text(&self) -> Result<String, PaperError> {
        let record = Record {
            version: RECORD_VERSION,
            day: self,
        };
        toml::to_string_pretty(&record).map_err(PaperError::io)
    }

    #[must_use]
    pub fn session_date(&self) -> &str {
        &self.session_date
    }

    /// Each ledger by its key ([`RouteAsset::key`]). A bare route id is a
    /// ledger from before assets, whose locks stand for every asset.
    pub fn routes(&self) -> impl Iterator<Item = (&String, &RouteDay)> {
        self.routes.iter().map(|(key, route)| (key, &route.ledger))
    }

    /// `at`'s own ledger.
    #[must_use]
    pub fn ledger(&self, at: RouteAsset<'_>) -> Option<&RouteDay> {
        self.routes.get(&at.key()).map(|route| &route.ledger)
    }

    /// Every close counted on `at`, in order, each with how it stood; `None`
    /// while some of that is missing, counted by an older build, or may be
    /// ([`Self::lose_closes`]).
    #[must_use]
    pub fn closes(&self, at: RouteAsset<'_>) -> Option<&[DayClose]> {
        match self.routes.get(&at.key()) {
            _ if self.closes_lost || self.lost => None,
            None => Some(&[]),
            Some(route) => {
                let whole = !route.partial && route.closes.iter().all(|one| one.stood.is_some());
                whole.then_some(&route.closes)
            }
        }
    }

    /// Since when `at`'s own ledger is locked for the date, and why; `None`
    /// also for a lock an older build took, which only its ledger names.
    #[must_use]
    pub fn held(&self, at: RouteAsset<'_>) -> Option<&Held> {
        self.routes.get(&at.key())?.held.as_ref()
    }

    /// When the kill switch tripped, where a build that notes it saw it.
    #[must_use]
    pub const fn killed_ms(&self) -> Option<i64> {
        self.killed_ms
    }

    /// Whether a rule's lock or pause on `at`'s own ledger refused entries
    /// when it was set, instead of only warning.
    #[must_use]
    pub fn refuses(&self, at: RouteAsset<'_>) -> bool {
        (self.routes.get(&at.key())).is_some_and(|route| route.refuses)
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
            .all(|route| route.ledger == RouteDay::default())
    }

    /// Whether `other` answers every order on this date as this day does.
    #[must_use]
    pub fn agrees(&self, other: &Self) -> bool {
        self.killed == other.killed && self.routes().eq(other.routes())
    }

    /// Closes may be missing on every route from here on, said also after a
    /// restart.
    pub const fn lose_closes(&mut self) {
        self.closes_lost = true;
    }

    /// Some of this date is not known, until the next one and also after a
    /// restart: a file that held it was lost.
    pub const fn lose(&mut self) {
        self.lost = true;
    }

    /// Whether some of this date is not known ([`Self::lose`]).
    #[must_use]
    pub const fn lost(&self) -> bool {
        self.lost
    }

    /// Whether the kill switch or a lock shuts any ledger for the date, or a
    /// pause did for a while.
    #[must_use]
    pub fn shut(&self) -> bool {
        self.killed || (self.routes()).any(|(_, day)| day.manual || day.shut_by_rule())
    }

    /// The local time is `time`: every ledger stands as it does until then.
    /// Whether one did not stand that late before.
    pub fn tell(&mut self, time: ClockTime) -> bool {
        let mut later = false;
        for route in self.routes.values_mut() {
            if let Some(stood) = (route.closes.last_mut()).and_then(|last| last.stood.as_mut())
                && stood.until < time
            {
                stood.until = time;
                later = true;
            }
        }
        later
    }

    /// Count a close on the ledger `key` names at `now_ms`, `time` in local
    /// time, and answer the ledger. A partial exit is a close too, folded into
    /// its position.
    pub fn close(
        &mut self,
        key: &str,
        trade: &ClosedTrade,
        now_ms: i64,
        time: ClockTime,
    ) -> &RouteDay {
        let route = self.routes.entry(key.to_owned()).or_default();
        route.count(trade.pnl_points, Some(trade), now_ms, time);
        &route.ledger
    }

    /// Count points no round trip carries: never the losing run.
    pub fn points(
        &mut self,
        key: &str,
        points: Decimal,
        now_ms: i64,
        time: ClockTime,
    ) -> &RouteDay {
        let route = self.routes.entry(key.to_owned()).or_default();
        route.count(points, None, now_ms, time);
        &route.ledger
    }

    /// Say whose the last close on `key` was; one that names its symbol
    /// keeps it.
    pub(crate) fn name_close(&mut self, key: &str, symbol: &str, money: Option<CloseMoney>) {
        let route = self.routes.get_mut(key);
        if let Some(close) = route.and_then(|route| route.closes.last_mut())
            && close.symbol.is_none()
        {
            (close.symbol, close.money) = (Some(symbol.to_owned()), money);
        }
    }

    /// Each ledger's key, the closes kept, and whether it counted some that
    /// are not among them.
    pub(crate) fn counted(&self) -> impl Iterator<Item = (&str, bool, &[DayClose])> {
        self.routes.iter().map(|(key, route)| {
            let traded = route.ledger.last.is_some() || route.ledger.sums() != Default::default();
            let partial = route.partial && (traded || !route.closes.is_empty());
            (key.as_str(), partial, route.closes.as_slice())
        })
    }

    /// Whether a lost file may have held closes on any ledger.
    pub(crate) const fn may_miss_closes(&self) -> bool {
        self.closes_lost || self.lost
    }

    /// Lock the ledger `key` names from `now_ms` for the rest of the date;
    /// it `refuses` entries, or only warns of them. The first lock of each
    /// kind stands; whether this one is new.
    pub fn lock(&mut self, key: &str, lock: DayLock, refuses: bool, now_ms: i64) -> bool {
        let route = self.routes.entry(key.to_owned()).or_default();
        let held = Held {
            since_ms: now_ms,
            why: lock.why().to_owned(),
        };
        let new = route.ledger.lock(lock);
        if new {
            route.held.get_or_insert(held);
            route.refuses |= refuses;
        }
        new
    }

    /// Take back every ledger's cutoff; the losses that tripped it stay
    /// counted, so it trips again at its hour. For a recording's lock alone
    /// (`trading_lock/replay.rs`): its one day may cross local midnight, where
    /// a cutoff ends, as it is a rule on the hour, while the day goes on. The
    /// live lock must never call it: its day ends there.
    pub(crate) fn lift_cutoffs(&mut self) {
        for route in self.routes.values_mut() {
            if let Some(why) = route.ledger.cutoff.take() {
                route.held.take_if(|held| held.why == why);
            }
        }
    }

    /// Pause entries on the ledger `key` names until `until_ms`. The pause
    /// answers the losing run, which starts over; it `refuses` as
    /// [`Self::lock`] does.
    pub fn pause(&mut self, key: &str, until_ms: i64, refuses: bool) {
        let route = self.routes.entry(key.to_owned()).or_default();
        route.refuses |= refuses;
        let ledger = &mut route.ledger;
        ledger.pause_until_ms = ledger.pause_until_ms.max(Some(until_ms));
        ledger.losing_streak = 0;
        if let Some(last) = &mut ledger.last {
            last.streak_before = 0;
            last.spent = true;
        }
    }

    /// The trader pauses entries on the ledger `key` names until `until_ms`, or as
    /// long as a longer pause stands. The losing run goes on: it has its own.
    /// Whether this one lasts longer than what stood.
    pub fn pause_asked(&mut self, key: &str, until_ms: i64) -> bool {
        let route = self.routes.entry(key.to_owned()).or_default();
        let new = route.asked_pause_until_ms < Some(until_ms);
        route.asked_pause_until_ms = route.asked_pause_until_ms.max(Some(until_ms));
        route.ledger.pause_until_ms = route.ledger.pause_until_ms.max(Some(until_ms));
        new
    }

    /// The lock's close `due` on the ledger `key` names was not shown done: one
    /// per symbol. Whether that is new.
    pub fn close_is_due(&mut self, key: &str, due: CloseDue) -> bool {
        let Some(route) = self.routes.get_mut(key) else {
            return false;
        };
        let same = |kept: &CloseDue| (&kept.symbol, &kept.account) == (&due.symbol, &due.account);
        if route.closes_due.iter().any(same) {
            return false;
        }
        route.closes_due.retain(|kept| kept.symbol != due.symbol);
        route.closes_due.push(due);
        true
    }

    /// The lock's close of `symbol` there, while it is due.
    pub fn close_due(&mut self, key: &str, symbol: &str) -> Option<&mut CloseDue> {
        let mut closes = self.routes.get_mut(key)?.closes_due.iter_mut();
        closes.find(|kept| kept.symbol == symbol)
    }

    /// The lock's close of `symbol` there is done. Whether one was due.
    pub fn close_is_done(&mut self, key: &str, symbol: &str) -> bool {
        let Some(route) = self.routes.get_mut(key) else {
            return false;
        };
        let before = route.closes_due.len();
        route.closes_due.retain(|kept| kept.symbol != symbol);
        route.closes_due.len() != before
    }

    /// Each ledger's key with every close of the lock not shown done there.
    pub fn closes_due(&self) -> impl Iterator<Item = (&str, &CloseDue)> {
        (self.routes.iter())
            .flat_map(|(key, route)| route.closes_due.iter().map(move |due| (&**key, due)))
    }

    /// Until when the trader's own pause stands on `at`'s own ledger.
    #[must_use]
    pub fn asked_pause(&self, at: RouteAsset<'_>) -> Option<i64> {
        self.routes.get(&at.key())?.asked_pause_until_ms
    }

    /// The kill switch tripped at `now_ms`: it locks every route and asset
    /// for the rest of the date. Whether it had not tripped before.
    pub fn kill(&mut self, now_ms: i64) -> bool {
        let new = !std::mem::replace(&mut self.killed, true);
        if new {
            self.killed_ms = Some(now_ms);
        }
        new
    }

    /// Every lock and pause of `other` stands here too; its results are not
    /// counted.
    pub fn keep_locks_of(&mut self, other: Self) {
        for (key, mut theirs) in other.routes {
            let route = self.routes.entry(key).or_default();
            route.keep_held_of(&mut theirs);
            route.ledger.keep_locks_of(theirs.ledger);
        }
        self.keep_kill_of(other.killed, other.killed_ms);
    }

    fn keep_kill_of(&mut self, killed: bool, killed_ms: Option<i64>) {
        self.killed |= killed;
        self.killed_ms = self.killed_ms.into_iter().chain(killed_ms).min();
    }

    /// The stricter of this day and `other`, another record of the same
    /// date: each figure's worse one and every lock of both, so the result
    /// may be worse than either. A list of closes is kept where the ledgers
    /// agree.
    pub fn strictest(&mut self, mut other: Self) {
        self.closes_lost |= other.closes_lost;
        self.lost |= other.lost;
        for key in other.routes.keys() {
            self.routes.entry(key.clone()).or_default();
        }
        for (key, route) in &mut self.routes {
            let mut theirs = other.routes.remove(key).unwrap_or_default();
            route.keep_held_of(&mut theirs);
            if route.ledger == theirs.ledger {
                if route.partial {
                    route.partial = theirs.partial;
                    route.closes = theirs.closes;
                } else if !theirs.partial {
                    unname(&mut route.closes, &theirs.closes);
                }
            } else {
                route.strictest(theirs);
            }
        }
        self.keep_kill_of(other.killed, other.killed_ms);
    }
}
