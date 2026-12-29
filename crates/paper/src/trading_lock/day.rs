//! The day under the lock's rules: when a result, a losing run or the hour
//! locks it, and what a lock says. The day itself is kept by
//! [`crate::kept_day`]; the rules here read it and ask it to lock.

use rust_decimal::Decimal;

use super::moved::Breach;
use super::unread_day::Counted;
use super::{ClockTime, LockDay, LockMode, LockRefusal, LockRule, LockRules, LossBasis, fmt};
use crate::kept_day::{DayLock, KeptDay, MANUAL_SENTENCE, RouteAsset, RouteDay};

pub(super) const MINUTE_MS: i64 = 60_000;

/// The session date in force: the day kept and the rules judging it.
#[derive(Debug, Clone)]
pub(super) struct Today {
    /// The rules frozen at the day's first activity.
    pub rules: LockRules,
    pub kept: KeptDay,
}

impl From<LockDay> for Today {
    fn from(day: LockDay) -> Self {
        let LockDay {
            session_date,
            rules,
            routes,
            killed,
        } = day;
        let kept = KeptDay::resume(session_date, routes, killed)
            .refusing(|key| rules.mode_for(RouteAsset::asset_of(key)) == LockMode::Refuse);
        Self { rules, kept }
    }
}

impl Today {
    /// The day as its file holds it ([`super::store::DAY_FILE`]).
    pub(super) fn saved(&self) -> LockDay {
        LockDay {
            session_date: self.kept.session_date().to_owned(),
            rules: self.rules.clone(),
            routes: (self.kept.routes())
                .map(|(key, ledger)| (key.clone(), ledger.clone()))
                .collect(),
            killed: self.kept.killed(),
        }
    }

    /// Count on the ledger `key` names at `now_ms`, `time` in local time, and
    /// lock or pause it as its rules say.
    pub(super) fn count(&mut self, key: &str, counted: &Counted, now_ms: i64, time: ClockTime) {
        let rules = self.rules.for_asset(RouteAsset::asset_of(key));
        let ledger = match counted {
            Counted::Close(trade) => self.kept.close(key, trade, now_ms, time),
            Counted::Points(points) => self.kept.points(key, *points, now_ms, time),
        };
        // Points without a position never start a pause.
        let pause = matches!(counted, Counted::Close(_)).then(|| pause_due(rules, ledger, now_ms));
        let refuses = rules.mode == LockMode::Refuse;
        if let Some(sentence) = loss_limit(rules, ledger) {
            let lock = DayLock::DailyLoss(sentence);
            self.kept.lock(key, lock, refuses, now_ms);
        }
        if let Some(until_ms) = pause.flatten() {
            self.kept.pause(key, until_ms, refuses);
        }
    }

    /// Keep the cutoff on every route whose day it holds at `time`, told
    /// with `now_ms`; whether it tripped on any now.
    pub(super) fn trip_cutoff(&mut self, time: ClockTime, now_ms: i64) -> bool {
        let tripped: Vec<(String, bool, String)> = (self.kept.routes())
            .filter_map(|(key, ledger)| {
                let rules = self.rules.for_asset(RouteAsset::asset_of(key));
                let sentence = cutoff(rules, ledger, time)?;
                Some((key.clone(), rules.mode == LockMode::Refuse, sentence))
            })
            .collect();
        let any = !tripped.is_empty();
        for (key, refuses, sentence) in tripped {
            let lock = DayLock::Cutoff(sentence);
            self.kept.lock(&key, lock, refuses, now_ms);
        }
        any
    }

    /// What stands against any entry on `at` by its own name: its own ledger's lock,
    /// else its route's bare ledger's - a day saved before assets, whose
    /// trades name no asset - which stands for every asset that date. In
    /// warn mode too the trader's own lock and pause refuse, and so does one
    /// set in refuse mode whose rules only the lost day file held.
    pub(super) fn breach_here(
        &self,
        at: RouteAsset<'_>,
        rules: &LockRules,
        now_ms: i64,
    ) -> Option<Breach> {
        let bare = (self.kept.ledger(at.route.into())).filter(|_| !at.asset.is_empty());
        let own = self.kept.ledger(at);
        let found = (own.into_iter().chain(bare)).find_map(|day| {
            let refusal = day.day_breach(rules, now_ms)?;
            let pause = day.pause_left_ms(now_ms).unwrap_or(0);
            Some(Breach {
                always: refusal.rule == LockRule::Manual || self.kept.refuses(at),
                lasts_ms: (refusal.rule == LockRule::Pause).then_some(pause),
                refusal,
                old: false,
            })
        });
        let asked = self.kept.asked_pause(at).filter(|until| *until > now_ms);
        let Some(until_ms) = asked else {
            return found;
        };
        // One that only warns never stands before the trader's own pause, nor does
        // a losing run's that ends sooner.
        let stands = found.as_ref().is_some_and(|found| {
            let ends = own.and_then(|day| day.pause_until_ms);
            found.refuses(rules) && (found.refusal.rule != LockRule::Pause || ends > Some(until_ms))
        });
        if stands {
            return found;
        }
        let refusal = LockRefusal {
            rule: LockRule::Pause,
            sentence: format!("you paused entries here: {} left", left(until_ms - now_ms)),
        };
        Some(Breach {
            refusal,
            always: true,
            lasts_ms: Some(until_ms - now_ms),
            old: false,
        })
    }
}

/// The sentence of the daily limit `ledger` reached and is not locked for yet.
fn loss_limit(rules: &LockRules, ledger: &RouteDay) -> Option<String> {
    let loss = &rules.daily_loss;
    if !loss.enabled || ledger.locked.is_some() {
        return None;
    }
    let counted = ledger.loss_points(loss.basis);
    (counted >= loss.limit_points).then(|| loss_sentence(loss.basis, counted, loss.limit_points))
}

/// Until when the losing run on `ledger` pauses entries, once it is long enough.
fn pause_due(rules: &LockRules, ledger: &RouteDay, now_ms: i64) -> Option<i64> {
    let pause = &rules.pause;
    (pause.enabled && pause.after_losses > 0 && ledger.losing_streak >= pause.after_losses)
        .then(|| now_ms + i64::from(pause.minutes) * MINUTE_MS)
}

/// The cutoff's sentence once `time` reached it while a switched-on
/// condition holds on `ledger` and it did not trip before.
fn cutoff(rules: &LockRules, ledger: &RouteDay, time: ClockTime) -> Option<String> {
    let cutoff = &rules.cutoff;
    if !cutoff.enabled || ledger.cutoff.is_some() || time < cutoff.at {
        return None;
    }
    let last = ledger.last_points();
    let mut why = Vec::new();
    if cutoff.when_day_negative && ledger.net_points < Decimal::ZERO {
        why.push(format!("the day is at {} pts", fmt(ledger.net_points)));
    }
    if cutoff.when_last_trade_lost && last < Decimal::ZERO {
        why.push(format!("the last position lost {} pts", fmt(-last)));
    }
    (!why.is_empty()).then(|| {
        format!(
            "from {} {} - no entries until tomorrow",
            cutoff.at,
            why.join(" and "),
        )
    })
}

impl RouteDay {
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
        Some(LockRefusal {
            rule: LockRule::Pause,
            sentence: format!(
                "{} losing closes in a row: entries pause {} min, {} left",
                pause.after_losses,
                pause.minutes,
                left(left_ms),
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

/// `14m 05s`, a second begun being one.
fn left(ms: i64) -> String {
    let seconds = (ms + 999) / 1000;
    format!("{}m {:02}s", seconds / 60, seconds % 60)
}

/// What the lock does as its auto-flatten fires; nothing has filled yet.
pub(super) const CLOSING: &str = "the lock is closing the position; ";

/// The auto-flatten's sentence, e.g. `day loss -1104 with open positions
/// passed your limit of -1000 by 100 pts or more - no entries until ...`, led
/// in refuse mode by what the lock is `doing`: [`CLOSING`] as it fires,
/// nothing for the rest of the day, when only the broker knows how it went.
/// Warn mode flattens nothing and says so.
pub(super) fn flatten_sentence(rules: &LockRules, loss: Decimal, doing: &str) -> String {
    let done = match rules.mode {
        LockMode::Refuse => format!("{doing}no entries until tomorrow"),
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
        "{what} -{} {verb} your limit of -{} pts - no entries until tomorrow",
        fmt(loss),
        fmt(limit),
    )
}
