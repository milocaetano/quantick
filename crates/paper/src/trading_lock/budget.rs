//! What is left of the day's limit, open positions included: the size it
//! allows an entry, the stop it bounds — a working entry's edited stop too —
//! and the auto-flatten past it.
//!
//! Contract: every figure is points times contracts, the unit of the
//! journal's `pnl_points` and of `Position::open_points`. An entry over the
//! size allowed is trimmed to it in refuse mode — its reducing part is never
//! cut — and refused only when nothing of it would be left; warn mode sends
//! it whole and says so. The read's `size_allowed_now` is [`allowed_size`]
//! on the same figures, so the read and the gate cannot disagree.

use rust_decimal::Decimal;

use super::{
    Answer, Entry, LockMode, LockRefusal, LockRule, LockRules, LossRule, RouteDay, fmt, said,
    stop_breach,
};

/// What is left of the daily limit with `open` points still open; `None`
/// while that rule is off. Negative once the day passed it.
#[must_use]
pub(super) fn remaining(rules: &LockRules, ledger: &RouteDay, open: Decimal) -> Option<Decimal> {
    let loss = &rules.daily_loss;
    loss.enabled
        .then(|| loss.limit_points - ledger.loss_with_open(loss.basis, open))
}

/// The largest position an entry may leave: the max size, and what is
/// `left` of the limit over each contract's margin, rounded down, with one
/// last contract while the final-contract margin is left. `None` while
/// neither rule stands.
#[must_use]
pub(super) fn allowed_size(rules: &LockRules, left: Option<Decimal>) -> Option<Decimal> {
    let max = (rules.max_size.enabled).then_some(rules.max_size.contracts);
    let Some(left) = left else {
        return max;
    };
    let budget = budget_size(&rules.daily_loss, left);
    Some(max.map_or(budget, |max| max.min(budget)))
}

/// Contracts `left` points pay for: zero below the final-contract margin,
/// or with a margin no file should hold (zero or less).
fn budget_size(loss: &LossRule, left: Decimal) -> Decimal {
    let margin = loss.contract_margin_points;
    if left < loss.final_contract_points || margin <= Decimal::ZERO {
        return Decimal::ZERO;
    }
    // A margin so small that the size overflows caps nothing.
    left.checked_div(margin)
        .map_or(Decimal::MAX, |size| size.floor().max(Decimal::ONE))
}

/// What stands against any entry while too little of the limit is left
/// for even the last contract, open positions included. It is not latched:
/// the open result can give it back.
pub(super) fn standing(rules: &LockRules, ledger: &RouteDay, open: Decimal) -> Option<LockRefusal> {
    let left = remaining(rules, ledger, open)?;
    let loss = &rules.daily_loss;
    if budget_size(loss, left) > Decimal::ZERO {
        return None;
    }
    let limit = fmt(loss.limit_points);
    let sentence = if left <= Decimal::ZERO {
        format!(
            "day loss -{} with open positions reached your limit of -{limit} pts - no entries while it stands",
            fmt(loss.limit_points - left),
        )
    } else {
        format!(
            "{} pts left of your {limit} pts day limit with open positions - a last contract needs {}",
            fmt(left),
            fmt(loss.final_contract_points),
        )
    };
    Some(LockRefusal {
        rule: LockRule::DailyLoss,
        sentence,
    })
}

/// The lock's word on one entry once nothing stands against every entry:
/// trimmed to the size allowed, then its stop judged at that size.
pub(super) fn judge_entry(
    rules: &LockRules,
    ledger: &RouteDay,
    open: Decimal,
    entry: &Entry,
) -> Answer {
    let left = remaining(rules, ledger, open);
    let mut quantity = entry.quantity;
    let mut trim = None;
    if let Some(allowed) = allowed_size(rules, left)
        && entry.exposure > allowed
    {
        let (rule, why) = size_reason(rules, left, allowed);
        let to = (entry.quantity - (entry.exposure - allowed)).max(entry.reducing);
        let opens = to - entry.reducing;
        if opens <= Decimal::ZERO && entry.reducing <= Decimal::ZERO {
            let sentence = format!(
                "this order leaves {} contracts open - {why}",
                fmt(entry.exposure)
            );
            return said(rules.mode, LockRefusal { rule, sentence });
        }
        if rules.mode == LockMode::Warn {
            let sentence = format!("would be trimmed to {} by the lock - {why}", fmt(opens));
            return Answer::Warn(LockRefusal { rule, sentence }.into());
        }
        let sentence = format!("trimmed to {} by the lock - {why}", fmt(opens));
        quantity = to;
        trim = Some(LockRefusal { rule, sentence });
    }
    if let Some(refusal) = stop_refusal(rules, left, entry, quantity - entry.reducing) {
        return said(rules.mode, refusal);
    }
    trim.map_or(Answer::Pass, |note| Answer::Trim {
        to: quantity,
        note: note.into(),
    })
}

/// The lock's word on a working entry's or the position's new stop: the stop
/// rules alone, at its whole size. What stands against new entries and the size never ask,
/// so a day locked by a pause or its loss judges the stop all the same.
/// `farthest` is the farthest stop it leaves, or for a ladder what its contracts
/// risk shared out where that is less, `None` when it takes one off, and `open` what is open beside the position the stop is of. Taken off
/// risks more than any distance, so a day limit answers it as it
/// answers one moved too far.
pub(super) fn judge_stop(
    rules: &LockRules,
    ledger: &RouteDay,
    open: Decimal,
    entry: &Entry,
    farthest: Option<Decimal>,
) -> Answer {
    let left = remaining(rules, ledger, open);
    let opens = entry.quantity - entry.reducing;
    if opens <= Decimal::ZERO {
        return Answer::Pass;
    }
    (stop_breach(rules, entry))
        .or_else(|| match farthest {
            Some(points) => stop_budget(rules, left, entry.held, points, opens),
            None => left.map(|left| no_stop(rules, left)),
        })
        .map_or(Answer::Pass, |refusal| said(rules.mode, refusal))
}

/// An edit that takes a stop off while a day limit stands.
fn no_stop(rules: &LockRules, left: Decimal) -> LockRefusal {
    LockRefusal {
        rule: LockRule::StopBudget,
        sentence: format!(
            "without that stop nothing holds the loss to the {} pts left of your day limit with its {} \
             pts overshoot",
            fmt((left + rules.auto_flatten.overshoot_points).max(Decimal::ZERO)),
            fmt(rules.auto_flatten.overshoot_points),
        ),
    }
}

/// The stop rule, then the day's budget, on the `opens` new contracts.
fn stop_refusal(
    rules: &LockRules,
    left: Option<Decimal>,
    entry: &Entry,
    opens: Decimal,
) -> Option<LockRefusal> {
    (opens > Decimal::ZERO)
        .then(|| {
            stop_breach(rules, entry)
                .or_else(|| stop_budget(rules, left, entry.held, entry.stop_points?, opens))
        })
        .flatten()
}

/// Which bound holds the size, and why, in the trader's words.
fn size_reason(rules: &LockRules, left: Option<Decimal>, allowed: Decimal) -> (LockRule, String) {
    let max = &rules.max_size;
    match left {
        Some(left) if !max.enabled || allowed < max.contracts => (
            LockRule::DailyLoss,
            format!(
                "{} pts left of your {} pts day limit allows {}",
                fmt(left),
                fmt(rules.daily_loss.limit_points),
                fmt(allowed),
            ),
        ),
        _ => (
            LockRule::MaxSize,
            format!("your max size is {}", fmt(max.contracts)),
        ),
    }
}

/// An entry whose stop would lose more than is left of the limit and its
/// overshoot: `opens` new contracts and the position already on its side,
/// all stopped `points` away, at its farthest stop. `None` without a limit.
fn stop_budget(
    rules: &LockRules,
    left: Option<Decimal>,
    held: Decimal,
    points: Decimal,
    opens: Decimal,
) -> Option<LockRefusal> {
    let risk = (opens + held) * points;
    let cap = left? + rules.auto_flatten.overshoot_points;
    (risk > cap).then(|| LockRefusal {
        rule: LockRule::StopBudget,
        sentence: format!(
            "this entry's stop risks {} pts ({} x {} pts) - over the {} pts left of your day limit \
             with its {} pts overshoot",
            fmt(risk),
            fmt(opens + held),
            fmt(points),
            fmt(cap.max(Decimal::ZERO)),
            fmt(rules.auto_flatten.overshoot_points),
        ),
    })
}

/// The loss at which the auto-flatten fires on `ledger` now: the day, `open`
/// points included, passed the limit by the overshoot and it never fired
/// this date.
pub(super) fn flattens_at(rules: &LockRules, ledger: &RouteDay, open: Decimal) -> Option<Decimal> {
    let loss = &rules.daily_loss;
    if !loss.enabled || !rules.auto_flatten.enabled || ledger.flattened.is_some() {
        return None;
    }
    let counted = ledger.loss_with_open(loss.basis, open);
    (counted >= loss.limit_points + rules.auto_flatten.overshoot_points).then_some(counted)
}
