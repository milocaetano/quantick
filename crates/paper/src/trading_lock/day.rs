//! One route and asset's day: the result, the losing run and what they lock.

use quantick_engine::Side;
use quantick_trading::{ClosedTrade, Positions};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{ClockTime, LockDay, LockMode, LockRefusal, LockRule, LockRules, LossBasis, fmt};
use crate::route::Route;

/// A route and the asset traded on it: one day ledger, judged by that
/// asset's rules ([`LockRules::for_asset`]). The asset is the market key
/// market settings use (`WIN` for every WIN contract). An empty asset is the
/// route's own ledger, what an account told no asset trades on.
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

impl LockDay {
    /// `at`'s own ledger.
    #[must_use]
    pub fn ledger(&self, at: RouteAsset<'_>) -> Option<&RouteDay> {
        self.routes.get(&at.key())
    }

    /// `at`'s ledger to change.
    pub(super) fn ledger_mut(&mut self, at: RouteAsset<'_>) -> &mut RouteDay {
        self.routes.entry(at.key()).or_default()
    }

    /// What stands against any entry on `at` now: its own ledger's lock,
    /// else its route's bare ledger's - a day saved before assets, whose
    /// trades name no asset - which stands for every asset that date.
    pub(super) fn breach(
        &self,
        at: RouteAsset<'_>,
        rules: &LockRules,
        now_ms: i64,
    ) -> Option<LockRefusal> {
        let bare = (self.routes.get(at.route.id())).filter(|_| !at.asset.is_empty());
        (self.ledger(at).into_iter().chain(bare)).find_map(|day| day.day_breach(rules, now_ms))
    }
}

const MINUTE_MS: i64 = 60_000;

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
    /// ([`super::TradingLock::lock_now`]).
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

impl RouteDay {
    /// Count one close; a partial exit is one too, so count positions by `PositionMark`.
    pub(super) fn record(&mut self, rules: &LockRules, trade: &ClosedTrade, now_ms: i64) {
        self.count_points(rules, trade.pnl_points);
        self.count_streak(trade);
        self.pause_on_run(rules, now_ms);
    }

    /// Start the pause once the losing run reached its length.
    fn pause_on_run(&mut self, rules: &LockRules, now_ms: i64) {
        let pause = &rules.pause;
        if pause.enabled && pause.after_losses > 0 && self.losing_streak >= pause.after_losses {
            let until = now_ms + i64::from(pause.minutes) * MINUTE_MS;
            self.pause_until_ms = self.pause_until_ms.max(Some(until));
            self.losing_streak = 0;
            if let Some(last) = &mut self.last {
                last.streak_before = 0;
                last.spent = true;
            }
        }
    }

    pub(super) fn count_points(&mut self, rules: &LockRules, pnl: Decimal) {
        self.net_points += pnl;
        if pnl < Decimal::ZERO {
            self.gross_loss_points -= pnl;
        }
        self.best_points = self.best_points.max(self.net_points);
        self.lock_at_limit(rules);
    }

    /// Lock the day once its loss reached the limit.
    fn lock_at_limit(&mut self, rules: &LockRules) {
        let loss = &rules.daily_loss;
        if loss.enabled && self.locked.is_none() {
            let counted = self.loss_points(loss.basis);
            if counted >= loss.limit_points {
                self.locked = Some(loss_sentence(loss.basis, counted, loss.limit_points));
            }
        }
    }

    /// Fold in `old`, the day of a contract that now trades under this one's
    /// asset, so nothing already used is handed back. Losses add up and any
    /// lock either has stands. The two sequences cannot be interleaved, so the
    /// rest takes the stricter reading: a gain counts only on a family with no
    /// day yet, the falls from the best add up, the losing runs count as one,
    /// the later pause stands and a losing last position goes before a winning
    /// one. `seen` is `old` as it was folded before, `None` too when that note
    /// was lost: then its losses count twice, and a gain still once. What the
    /// sums reach locks or pauses now.
    pub(super) fn fold_in(
        &mut self,
        old: &Self,
        seen: Option<&Self>,
        rules: &LockRules,
        now_ms: i64,
    ) {
        let none = Self::default();
        let before = seen.unwrap_or(&none);
        let mut net = old.net_points - before.net_points;
        if *self != none {
            net = net.min(Decimal::ZERO);
        }
        let fall = |day: &Self| day.loss_points(LossBasis::Peak);
        self.net_points += net;
        self.gross_loss_points +=
            (old.gross_loss_points - before.gross_loss_points).max(Decimal::ZERO);
        self.best_points += net + (fall(old) - fall(before)).max(Decimal::ZERO);

        // A run that ended and began again since `seen` counts whole.
        let run = self.losing_streak;
        let more = if seen.is_some_and(|seen| seen.last == old.last) {
            0
        } else {
            old.losing_streak
        };
        self.losing_streak = run.saturating_add(more);
        let rank = |mark: &PositionMark| {
            let lost = -mark.pnl_points;
            (lost > Decimal::ZERO, mark.opened_ms, lost)
        };
        match (&mut self.last, &old.last) {
            (Some(own), Some(theirs)) if rank(theirs) <= rank(own) => {
                own.streak_before = own.streak_before.saturating_add(more);
            }
            (own, Some(theirs)) => {
                let streak_before = theirs.streak_before.saturating_add(run);
                *own = Some(PositionMark {
                    streak_before,
                    ..theirs.clone()
                });
            }
            (_, None) => {}
        }

        self.pause_until_ms = self.pause_until_ms.max(old.pause_until_ms);
        // Locked, not flattened: another contract's position may be open here,
        // and the family's own auto-flatten must still guard it.
        let flattened = (old.flattened.as_ref())
            .map(|flattened| flatten_sentence(rules, flattened.loss_points, ""));
        let locked = self.locked.take().or_else(|| old.locked.clone());
        self.locked = locked.or(flattened);
        self.cutoff = self.cutoff.take().or_else(|| old.cutoff.clone());
        self.manual |= old.manual;
        self.lock_at_limit(rules);
        if more > 0 {
            self.pause_on_run(rules, now_ms);
        }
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
        // The lock reads the result before fees; a spent position adds nothing.
        let run = Positions::losing_run_after(last.streak_before, last.pnl_points);
        self.losing_streak = if last.spent {
            run.min(last.streak_before)
        } else {
            run
        };
    }

    /// Trip the cutoff once `time` reached it while a switched-on condition
    /// holds; whether it tripped now.
    pub(super) fn trip_cutoff(&mut self, rules: &LockRules, time: ClockTime) -> bool {
        let cutoff = &rules.cutoff;
        if !cutoff.enabled || self.cutoff.is_some() || time < cutoff.at {
            return false;
        }
        let last = self
            .last
            .as_ref()
            .map_or(Decimal::ZERO, |last| last.pnl_points);
        let mut why = Vec::new();
        if cutoff.when_day_negative && self.net_points < Decimal::ZERO {
            why.push(format!("the day is at {} pts", fmt(self.net_points)));
        }
        if cutoff.when_last_trade_lost && last < Decimal::ZERO {
            why.push(format!("the last position lost {} pts", fmt(-last)));
        }
        if why.is_empty() {
            return false;
        }
        self.cutoff = Some(format!(
            "from {} {} - no entries until the next session",
            cutoff.at,
            why.join(" and "),
        ));
        true
    }

    /// The day's loss as `basis` counts it, never negative.
    #[must_use]
    pub fn loss_points(&self, basis: LossBasis) -> Decimal {
        match basis {
            LossBasis::Net => (-self.net_points).max(Decimal::ZERO),
            LossBasis::Gross => self.gross_loss_points,
            LossBasis::Peak => self.best_points - self.net_points,
        }
    }

    /// The day's loss as `basis` counts it with `open` points still open,
    /// never negative: an open loss counts as if closed now, an open gain
    /// buys back only on the net basis and from the day's best.
    #[must_use]
    pub fn loss_with_open(&self, basis: LossBasis, open: Decimal) -> Decimal {
        let result = self.net_points + open;
        match basis {
            LossBasis::Net => (-result).max(Decimal::ZERO),
            LossBasis::Gross => self.gross_loss_points + (-open).max(Decimal::ZERO),
            LossBasis::Peak => self.best_points.max(result) - result,
        }
    }

    /// What stands against any entry now: the trader's lock, the
    /// auto-flatten, the day's limit, the cutoff, then a pause.
    pub(super) fn day_breach(&self, rules: &LockRules, now_ms: i64) -> Option<LockRefusal> {
        if self.manual {
            return Some(LockRefusal {
                rule: LockRule::Manual,
                sentence: MANUAL_SENTENCE.to_owned(),
            });
        }
        if let Some(flattened) = &self.flattened {
            return Some(LockRefusal {
                rule: LockRule::AutoFlatten,
                sentence: flatten_sentence(rules, flattened.loss_points, ""),
            });
        }
        if let Some(sentence) = &self.locked {
            return Some(LockRefusal {
                rule: LockRule::DailyLoss,
                sentence: sentence.clone(),
            });
        }
        if let Some(sentence) = &self.cutoff {
            return Some(LockRefusal {
                rule: LockRule::Cutoff,
                sentence: sentence.clone(),
            });
        }
        let left_ms = self.pause_left_ms(now_ms)?;
        let pause = &rules.pause;
        let seconds = (left_ms + 999) / 1000;
        Some(LockRefusal {
            rule: LockRule::Pause,
            sentence: format!(
                "{} losing closes in a row: entries pause {} min, {}m {:02}s left",
                pause.after_losses,
                pause.minutes,
                seconds / 60,
                seconds % 60,
            ),
        })
    }

    /// How long the pause still stands, while it does.
    #[must_use]
    pub fn pause_left_ms(&self, now_ms: i64) -> Option<i64> {
        self.pause_until_ms
            .map(|until| until - now_ms)
            .filter(|left| *left > 0)
    }
}

/// What a trader's own lock says.
const MANUAL_SENTENCE: &str =
    "you locked entries here for the rest of the day - no entries until the next session";

/// What the lock does as its auto-flatten fires; nothing has filled yet.
pub(super) const CLOSING: &str = "the lock is closing the position; ";

/// The auto-flatten's sentence, e.g. `day loss -1104 with open positions
/// passed your limit of -1000 by 100 pts or more - no entries until ...`, led
/// in refuse mode by what the lock is `doing`: [`CLOSING`] as it fires,
/// nothing for the rest of the day, when only the broker knows how it went.
/// Warn mode flattens nothing and says so.
pub(super) fn flatten_sentence(rules: &LockRules, loss: Decimal, doing: &str) -> String {
    let done = match rules.mode {
        LockMode::Refuse => format!("{doing}no entries until the next session"),
        LockMode::Warn => "warn mode: nothing was flattened".to_owned(),
    };
    format!(
        "day loss -{} with open positions passed your limit of -{} by {} pts or more - {done}",
        fmt(loss),
        fmt(rules.daily_loss.limit_points),
        fmt(rules.auto_flatten.overshoot_points),
    )
}

/// The daily limit's sentence, e.g. `day loss -1240 passed your limit of
/// -1200 pts`.
fn loss_sentence(basis: LossBasis, loss: Decimal, limit: Decimal) -> String {
    let what = match basis {
        LossBasis::Net => "day loss",
        LossBasis::Gross => "day gross loss",
        LossBasis::Peak => "fall from the day's best",
    };
    let verb = if loss > limit { "passed" } else { "reached" };
    format!(
        "{what} -{} {verb} your limit of -{} pts - no entries until the next session",
        fmt(loss),
        fmt(limit),
    )
}
