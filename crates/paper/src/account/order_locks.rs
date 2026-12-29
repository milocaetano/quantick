//! The door for locks a host keeps beside the trading lock: each may still hold
//! back, trim or comment an order that lock let go.
//!
//! Contract:
//! - **After the trading lock, and only where it was asked** (`account/lock.rs`):
//!   an order that opens or grows a position at the size it let go, an exit or a
//!   reversal left resting without a position to reduce (`account/reducing.rs`),
//!   and a stop moved away or taken off; here alone also one of the position moved away
//!   within a profit. Closing, reducing, cancelling, tightening a stop,
//!   flattening and the kill switch never reach this door, whatever stands
//!   behind it. Capture orders and the scripted demo ask no lock at all.
//! - **The order's terms are the ones of [`crate::plugin_api`]**: the same
//!   question, answers and failures as an [`crate::plugin_api::OrderGate`], held
//!   to the same checks (`order_gate.rs`). With them goes the whole order, as
//!   [`LockQuestion`] tells it, and the lock whose day it is on: the host's own or
//!   a recording's.
//! - **A failure refuses.** So does a trim of a stop, which has no size.
//! - **A trim is judged again** by the trading lock at the new size, which may
//!   trim more or refuse; the order keeps the stops its size leaves it. A working
//!   order is not trimmed, so its new price is refused.
//! - **No part of a ladder goes untold.** One beyond the order's size, which would
//!   cover contracts held before, is left out of a new order, and that is said; a
//!   resting order is not given one, and one that has it is not moved, nor its
//!   stop loosened.
//! - **What became of the order is told** ([`Became`]) under the number it was
//!   judged by. Nothing told: it was refused here, or never went.
//! - **What stands against any entry is only shown** ([`OrderLocks::standing`],
//!   [`PaperAccount::entry_standing`]): on the entry buttons, never to an order or
//!   to an exit left resting.
//! - Without a door, or while it asks nothing about the route, nothing is built.

use std::cell::Cell;
use std::rc::Rc;

use quantick_engine::Side;
use quantick_trading::{Bracket, OrderId, VenueEvent};
use rust_decimal::Decimal;

use super::lock::{Admit, Away, LockGate, stop_points};
use super::{LockQuestion, PaperAccount, QuestionKind};
use crate::order_gate::{NoAnswer, checked};
use crate::plugin_api::{Answer, Ask, Entry, Failure, Question, Reason, Route, Rule};
use crate::trading_lock::LockHandle;

/// The rule a lock script's word stands on. What it says is shown on the strip of
/// the chart whose order it was, never as the toast.
pub const SCRIPT_LOCK: Rule = Rule {
    id: "script_lock",
    name: "lock script",
};

/// Locks a host keeps beside the trading lock, as one account asks them: two
/// accounts number their orders alike. See the module docs.
pub trait OrderLocks: std::fmt::Debug {
    /// Whether an order on `route` is asked about at all now.
    fn asks(&self, route: Route) -> bool;

    /// The word on `question`, which is about `order`, on the day `day` keeps.
    /// It comes in a bounded time, as the order waits for it.
    ///
    /// # Errors
    ///
    /// Why there is no answer to go by.
    fn judge(
        &self,
        question: &Question<'_>,
        order: &LockQuestion,
        day: &LockHandle,
    ) -> Result<Answer, Failure>;

    /// What these locks last said stands against any entry on `day`: read at every
    /// frame, so it asks none of them. No answer is [`Answer::Pass`].
    fn standing(&self, day: &LockHandle) -> Answer;

    /// What became of the order judged as number `order` ([`LockQuestion::id`]).
    fn became(&self, order: u64, what: Became<'_>);
}

/// What became of an order the locks here let go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Became<'a> {
    /// At the size these locks left, the trading lock refused it.
    Refused(&'a Reason),
    /// It was sent at `quantity`, and the venue said `events`: it may have
    /// rejected it there and then.
    Sent {
        quantity: Decimal,
        events: &'a [VenueEvent],
    },
}

/// The door as the account holds it.
#[derive(Debug, Default)]
pub(super) struct OrderLockDoor {
    locks: Option<Rc<dyn OrderLocks>>,
    judged: Cell<u64>,
}

/// An entry, or a working order at its new price, as it was asked for.
#[derive(Clone, Copy)]
pub(super) struct AskedEntry<'a> {
    pub kind: QuestionKind,
    pub side: Side,
    pub reference: Decimal,
    pub bracket: &'a Bracket,
    /// The working order it already is.
    pub except: Option<OrderId>,
    pub flat_only: bool,
}

/// A stop about to be moved away or taken off, as the trading lock measures it.
#[derive(Clone, Copy)]
pub(super) struct LooserStop<'a> {
    pub kind: QuestionKind,
    pub side: Side,
    /// The contracts of the order the stop is on.
    pub quantity: Decimal,
    pub reference: Decimal,
    pub bracket: &'a Bracket,
    pub entry: Entry,
    pub farthest: Option<Decimal>,
    /// What the position the stop is on already adds to the open result.
    pub own: Decimal,
    /// The order it is on fills only while flat.
    pub flat_only: bool,
}

impl PaperAccount {
    /// Ask `locks` too before an order goes; `None` asks nobody else.
    pub fn set_order_locks(&mut self, locks: Option<Rc<dyn OrderLocks>>) {
        self.order_locks.locks = locks;
    }

    /// The locks to ask about an order on this account's route now.
    pub(super) fn locks_beside(&self) -> Option<&Rc<dyn OrderLocks>> {
        let locks = self.order_locks.locks.as_ref()?;
        locks.asks(self.route_kind()).then_some(locks)
    }

    /// Whether the locks beside the trading lock are asked about orders here now.
    #[must_use]
    pub fn asks_beside(&self) -> bool {
        self.locks_beside().is_some()
    }

    /// The facts of a question without an order, for [`OrderLocks::standing`];
    /// `None` while [`Self::asks_beside`] is false. What it says of an order
    /// means nothing.
    #[must_use]
    pub fn standing_question(&self) -> Option<LockQuestion> {
        let (kind, side, none) = (QuestionKind::Entry, Side::Buy, Decimal::ZERO);
        (self.asks_beside())
            .then(|| self.whole_question(0, kind, side, (none, none), none, &Bracket::none()))
    }

    /// [`Self::lock_standing`], and what the locks beside it said last: what the
    /// entry buttons show. No order goes by it.
    #[must_use]
    pub fn entry_standing(&self) -> Answer {
        let own = self.lock_standing();
        let beside = (self.locks_beside().zip(self.trading_lock()))
            .map_or(Answer::Pass, |(locks, day)| locks.standing(day));
        match (own, beside) {
            (Answer::Refuse(own), _) => Answer::Refuse(own),
            (own, Answer::Pass | Answer::Trim { .. }) => own,
            (Answer::Warn(own), Answer::Warn(beside)) => {
                both(Some(own), Some(beside)).map_or(Answer::Pass, Answer::Warn)
            }
            (_, beside) => beside,
        }
    }

    /// `admit`, the trading lock's word on `asked`, once the locks beside it were
    /// asked at the size it lets go.
    pub(super) fn beside_entry(&self, admit: Admit, asked: AskedEntry<'_>) -> LockGate {
        let Some(locks) = self.locks_beside() else {
            return Ok(admit);
        };
        let AskedEntry {
            kind,
            side,
            reference,
            bracket,
            except,
            flat_only,
        } = asked;
        let whole = admit.quantity + admit.cut;
        let beyond = bracket.outsizes(whole);
        let bracket = &bracket.within(whole);
        let stop = |bracket: &Bracket| stop_points(bracket, Away::Around(reference));
        let goes = admit.protection(side, bracket);
        let growing = self.growing_entry(side, admit.quantity, except, stop(&goes), flat_only);
        // Trimmed to what it closes, it opens nothing.
        let Some((day, entry)) = growing else {
            return Ok(admit);
        };
        if beyond && except.is_some() {
            return Err(untold());
        }
        let left_out = beyond.then(|| script_reason(LEFT_OUT));
        let sizes = (whole, admit.quantity);
        let order = self.judged_order(kind, side, sizes, reference, &goes, flat_only);
        let answer = self.ask_beside(locks, Ask::Entry(entry), &order, day);
        let Answer::Trim { to, note } = answer else {
            let mut admit = admit.answered(answer, order.id)?;
            admit.note = spoken(admit.note, left_out);
            return Ok(admit);
        };
        let left = bracket.cut(side, whole, whole - to);
        let again = self.judge_entry(side, to, except, (&left, reference), flat_only);
        let again = again.inspect_err(|refusal| {
            locks.became(order.id, Became::Refused(refusal));
        })?;
        Ok(Admit {
            quantity: again.quantity,
            cut: whole - again.quantity,
            note: spoken(spoken(Some(note), again.note), left_out),
            warns: again.warns,
            question: None,
            order: Some(order.id),
        })
    }

    /// `admit`, the trading lock's word on `stop`, once the locks beside it were
    /// asked too.
    pub(super) fn beside_stop(&self, admit: Admit, stop: LooserStop<'_>) -> LockGate {
        let (Some(locks), Some(day)) = (self.locks_beside(), self.trading_lock()) else {
            return Ok(admit);
        };
        if stop.bracket.outsizes(stop.quantity) {
            return Err(untold());
        }
        let sizes = (stop.quantity, stop.quantity);
        let order = self.judged_order(
            stop.kind,
            stop.side,
            sizes,
            stop.reference,
            stop.bracket,
            stop.flat_only,
        );
        let ask = Ask::LooserStop {
            entry: stop.entry,
            farthest: stop.farthest,
            own: stop.own,
        };
        admit.answered(self.ask_beside(locks, ask, &order, day), order.id)
    }

    /// A working order goes whole or not at all: `admit`, or the refusal of one
    /// that was trimmed, with what to do `instead`.
    pub(super) fn untrimmed(&self, admit: Admit, instead: &str) -> LockGate {
        let whole = admit.quantity + admit.cut;
        let Some(note) = admit.note.as_ref().filter(|_| !admit.cut.is_zero()) else {
            return Ok(admit);
        };
        let refusal = Reason {
            rule: note.rule,
            sentence: format!(
                "a working order of {} goes whole or not at all{instead} ({})",
                quantick_engine::display::display_decimal(whole),
                note.sentence,
            ),
            question: note.question.clone(),
        };
        self.order_became(&admit, Became::Refused(&refusal));
        Err(refusal)
    }

    /// Tell the locks beside what became of the order `admit` let go.
    pub(super) fn order_became(&self, admit: &Admit, what: Became<'_>) {
        if let (Some(locks), Some(order)) = (&self.order_locks.locks, admit.order) {
            locks.became(order, what);
        }
    }

    fn ask_beside(
        &self,
        locks: &Rc<dyn OrderLocks>,
        ask: Ask,
        order: &LockQuestion,
        day: &LockHandle,
    ) -> Answer {
        let at = self.lock_at();
        let question = Question {
            route: at.route,
            asset: at.asset,
            ask,
        };
        checked(ask, || locks.judge(&question, order, day)).unwrap_or_else(|failure| {
            let failure = NoAnswer::Gate(failure);
            Answer::Refuse(match ask {
                Ask::LooserStop { .. } => failure.of_stop(),
                Ask::Standing | Ask::Entry(_) => failure.of_entry(),
            })
        })
    }

    fn judged_order(
        &self,
        kind: QuestionKind,
        side: Side,
        sizes: (Decimal, Decimal),
        reference: Decimal,
        bracket: &Bracket,
        flat_only: bool,
    ) -> LockQuestion {
        let id = self.order_locks.judged.get() + 1;
        self.order_locks.judged.set(id);
        self.whole_question(id, kind, side, sizes, reference, bracket)
            .when_filled(flat_only)
    }
}

impl Admit {
    /// This word with `answer` of the locks beside on order `order`, which trims
    /// nothing.
    fn answered(self, answer: Answer, order: u64) -> LockGate {
        let note = match answer {
            Answer::Refuse(refusal) => return Err(refusal),
            Answer::Warn(warning) => Some(warning),
            Answer::Pass | Answer::Trim { .. } => None,
        };
        Ok(Self {
            warns: self.warns || note.is_some(),
            note: spoken(self.note, note),
            order: Some(order),
            ..self
        })
    }
}

/// Said of a new order whose ladder had parts its size does not reach.
const LEFT_OUT: &str = "the part of its ladder beyond its size was left out";

fn script_reason(sentence: &str) -> Reason {
    Reason {
        rule: SCRIPT_LOCK,
        sentence: sentence.to_owned(),
        question: None,
    }
}

/// Why a resting order whose ladder has a part no lock can be told of stays.
pub(super) fn untold() -> Reason {
    script_reason(
        "its ladder has a part beyond its size, which no lock script can judge: a new order with parts that fit it goes",
    )
}

/// [`both`], standing on [`SCRIPT_LOCK`] when a lock script spoke: one message, on
/// its strip.
fn spoken(first: Option<Reason>, second: Option<Reason>) -> Option<Reason> {
    let of_script = |said: &Option<Reason>| said.as_ref().is_some_and(|r| r.rule == SCRIPT_LOCK);
    let script = of_script(&first) || of_script(&second);
    let mut said = both(first, second)?;
    if script {
        said.rule = SCRIPT_LOCK;
    }
    Some(said)
}

/// Two locks' words on one order: the message shows one text, so it holds both.
fn both(first: Option<Reason>, second: Option<Reason>) -> Option<Reason> {
    match (first, second) {
        (Some(first), Some(second)) => Some(Reason {
            rule: first.rule,
            sentence: format!("{}; {}", first.sentence, second.sentence),
            question: first.question.or(second.question),
        }),
        (first, second) => first.or(second),
    }
}

#[cfg(test)]
#[path = "order_locks_tests.rs"]
mod tests;
