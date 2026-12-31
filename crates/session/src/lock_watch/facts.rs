//! An account's question as the facts a lock script reads.
//!
//! Contract: a fact the account does not know stays unknown, in the account's
//! own words, never a zero or an empty list. Nothing here names the account,
//! its server or a file: a script, its answer and the log read only this.

use quantick_indicators::javascript::{
    AskKind, DAY_CLOSES, Fact, LockAccount, LockAsk, LockClose, LockDay, LockOrder, LockPosition,
    LockStop, Missing,
};
use quantick_paper::account::{HeldPosition, LockQuestion, QuestionKind, Unknown};
use quantick_paper::kept_day::DayClose;
use quantick_paper::trading_lock::{AccountDay, AssetDay, DayUnknown};
use quantick_trading::{Bracket, BracketTarget, Order, OrderId, OrderRole};
use rust_decimal::Decimal;

/// `question` as a script reads it, on a market traded in steps of `step`,
/// with no bars yet.
#[must_use]
pub fn ask(question: LockQuestion, step: Option<Decimal>) -> LockAsk {
    let (kind, moved) = kind(&question);
    LockAsk {
        kind,
        stops: stops(&question.bracket, question.admitted),
        symbol: question.symbol,
        asset: known(question.asset),
        side: question.side,
        quantity: question.admitted,
        step: step.ok_or_else(|| Missing::new("no size step is set for this market")),
        price: known(question.price),
        last: known(question.mark),
        time: known(question.mark_ms),
        clock: known(question.told_time).map(|time| time.to_string()),
        position: known(question.position).map(|held| held.as_ref().map(position)),
        orders: orders(question.working, question.unanswered_entries, moved),
        closing: known(question.unanswered_others),
        day: known(question.day).map(day),
        account: known(question.account).map(account),
        bars: Default::default(),
    }
}

/// The facts of `ask` that are not known, each with its reason.
#[must_use]
pub fn missing(ask: &LockAsk) -> Vec<(String, Missing)> {
    fn why<T>(fact: &Fact<T>) -> Option<Missing> {
        fact.as_ref().err().cloned()
    }
    let stops = (ask.position.as_ref().ok()).and_then(|held| why(&held.as_ref()?.stops));
    let unpriced = (ask.orders.iter().flatten()).find_map(|order| why(&order.price));
    let closes = (ask.day.as_ref().ok()).and_then(|day| why(&day.closes));
    let account = ask.account.as_ref().ok();
    let facts = [
        ("step", why(&ask.step)),
        ("price", why(&ask.price)),
        ("last", why(&ask.last)),
        ("time", why(&ask.time)),
        ("clock", why(&ask.clock)),
        ("position", why(&ask.position)),
        ("position.stops", stops),
        ("orders", why(&ask.orders)),
        ("orders.price", unpriced),
        ("closing", why(&ask.closing)),
        ("day", why(&ask.day)),
        ("day.closes", closes),
        ("account", why(&ask.account)),
        ("account.closed", account.and_then(|sums| why(&sums.closed))),
    ];
    let bars = (ask.bars.iter()).map(|(timeframe, bars)| (format!("bars.{timeframe}"), why(bars)));
    (facts.into_iter())
        .map(|(name, why)| (name.to_owned(), why))
        .chain(bars)
        .filter_map(|(name, why)| Some((name, why?)))
        .collect()
}

fn known<T>(fact: Result<T, Unknown>) -> Fact<T> {
    fact.map_err(|why| match why {
        // Its own words name the file, in a folder named after a person.
        Unknown::Day(DayUnknown::Unread(_)) => Missing::new("the saved day could not be read"),
        why => Missing::new(why.to_string()),
    })
}

/// What was asked, and the resting order it is about.
fn kind(question: &LockQuestion) -> (AskKind, Option<OrderId>) {
    match question.kind {
        QuestionKind::Entry => (AskKind::Entry, None),
        QuestionKind::Reprice(id) => (AskKind::Reprice, Some(id)),
        QuestionKind::StopLoosened(BracketTarget::Position) => (AskKind::PositionStop, None),
        // A ladder's own stop is an order, and protects the open position.
        QuestionKind::StopLoosened(BracketTarget::Order(id)) => {
            let held = question.position.as_ref().ok().and_then(Option::as_ref);
            let ladder = held.is_some_and(|held| held.protection.iter().any(|leg| leg.id == id));
            if ladder {
                (AskKind::PositionStop, None)
            } else {
                (AskKind::OrderStop, Some(id))
            }
        }
    }
}

/// The stops `bracket` rests for `quantity` contracts.
fn stops(bracket: &Bracket, quantity: Decimal) -> Vec<LockStop> {
    (bracket.fitted_parts(quantity).iter())
        .filter_map(|part| {
            Some(LockStop {
                quantity: part.quantity?,
                price: part.stop_loss?,
            })
        })
        .collect()
}

fn position(held: &HeldPosition) -> LockPosition {
    let open = &held.position;
    let own = (open.stop_loss).map(|price| {
        Ok(LockStop {
            quantity: open.quantity,
            price,
        })
    });
    let legs = held.protection.iter();
    let ladder = legs
        .filter(|leg| leg.role == OrderRole::StopLoss)
        .map(|leg| {
            Ok(LockStop {
                quantity: leg.quantity,
                price: price(leg)?,
            })
        });
    LockPosition {
        side: open.side,
        quantity: open.quantity,
        entry: open.avg_price,
        stops: own.into_iter().chain(ladder).collect(),
    }
}

fn price(order: &Order) -> Fact<Decimal> {
    (order.price).ok_or_else(|| Missing::new("it is a market order and has no price of its own"))
}

/// Every entry resting or on its way, but the one asked about.
fn orders(
    working: Result<Vec<Order>, Unknown>,
    unanswered: Result<Vec<Order>, Unknown>,
    moved: Option<OrderId>,
) -> Fact<Vec<LockOrder>> {
    let all = known(working)?.into_iter().chain(known(unanswered)?);
    let others: Vec<_> = all.filter(|order| Some(order.id) != moved).collect();
    // Such a part has no size to tell, and may cover what another order opens.
    if (others.iter()).any(|order| order.bracket.outsizes(order.quantity)) {
        return Err(Missing::new(
            "a resting order's ladder has a part beyond its size - cancel that order",
        ));
    }
    Ok((others.into_iter())
        .map(|order| LockOrder {
            side: order.side,
            quantity: order.quantity,
            price: price(&order),
            stops: stops(&order.bracket, order.quantity),
        })
        .collect())
}

fn account(day: AccountDay) -> LockAccount {
    LockAccount {
        currency: day.currency,
        closed: day.closed.map_err(|why| Missing::new(why.to_string())),
        others: day.others,
    }
}

fn day(day: AssetDay) -> LockDay {
    LockDay {
        date: day.session_date,
        result: day.ledger.net_points,
        lost: day.ledger.gross_loss_points,
        best: day.ledger.best_points,
        losing_streak: day.ledger.losing_streak,
        closes: known(day.closes.map_err(Unknown::Day)).and_then(closes),
    }
}

/// Every close of a day, or none of them: part of a day would read as whole.
fn closes(day: Vec<DayClose>) -> Fact<Vec<LockClose>> {
    if day.len() > DAY_CLOSES {
        let why = format!("the day has {} closes, over {DAY_CLOSES}", day.len());
        return Err(Missing::new(why));
    }
    let mut day_result = Decimal::ZERO;
    let close = |close: DayClose| {
        let stood =
            (close.stood).ok_or_else(|| Missing::new(DayUnknown::ClosesMissing.to_string()))?;
        day_result += close.points;
        Ok(LockClose {
            time: stood.from.to_string(),
            until: stood.until.to_string(),
            result: close.points,
            day_result,
            position_result: stood.position,
        })
    };
    day.into_iter().map(close).collect()
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
