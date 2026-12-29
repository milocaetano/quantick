//! The orders that went for what they reduce of the position, without a word of
//! the trading lock when they only reduce it, and what becomes of them once they
//! no longer do.
//!
//! Contract: an order counts while it works when it alone took off no more than
//! was open as it was placed or last moved. Other orders and closes on their way
//! do not matter. One that alone would have opened went as an entry and does
//! not count, but for a resting order that also closed something then: once it
//! would open more than it was let go for, what is said here holds for it too,
//! until the lock lets it go as the entry it has become. While a lock is on:
//! - With nothing left to reduce it is judged as the entry it has become, by the
//!   trading lock and then by the locks beside it. Let go, it stays. Refused, or
//!   allowed only smaller, it is cancelled, and that is said with the reason. A
//!   broker may fill it before the cancel arrives, or refuse the cancel: that is
//!   said when it happens, and nothing is sent to close what it opened. One that
//!   stays is not judged again by its own terms, but goes once the lock refuses
//!   every entry.
//! - On the simulator it fills for no more than is open, and what is left of it
//!   is judged after that print.
//! - At a broker, no order can be made smaller and it may be the only stop: one
//!   larger than what is still open stays, and what it would open is said if the
//!   lock would refuse it, again when that changes. The lock can be passed by
//!   that difference, and by two orders that fill before a cancel arrives.
//!
//! What the lock only warns of is only said. Nothing is ever cancelled while the
//! position it reduces is open. A broker that lists none may be wrong: until
//! fills show that it closed ([`quantick_trading::BrokerVenue::position_proven`])
//! the order stays, and after a few reads that is said. At a broker all of it
//! waits for a second read that shows the same with no fill in between, and
//! nothing happens while the position or an order there is in doubt, nor in the
//! first reads after that: a terminal just logged in may list its orders before
//! its position, and the venue needs two reads to say that its lists disagree.
//! Not known here, and so left alone: orders resting since before a restart, or
//! since the broker served another chart, and one whose answer was lost and
//! that the broker showed later. An exit placed beside one of them is asked
//! about, as beside an entry.

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_trading::{
    BracketTarget, EntryKind, FillRole, Order, OrderId, RejectReason, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;

use super::order_locks::Became;
use super::{PaperAccount, fmt_decimal, side_word};
use crate::trading_lock::{Answer, LockHandle, Reason};

/// How many reads after a doubt at a broker nothing is done in.
const READS_AFTER_DOUBT: u64 = 3;
/// How many reads a fill may come after the list that lacks its position.
const READS_FOR_FILL: u64 = 3;

/// What an order would do, filled whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Filled {
    #[default]
    Reduces,
    /// It closes what is open and opens this much the other way.
    Turns(Decimal),
    /// Nothing is left for it to reduce.
    Opens,
}

#[derive(Debug, Default)]
struct Watched {
    /// What it was let go to open beside what it closed: zero for an exit.
    opens: Decimal,
    /// What it would do now; no more than it was let go for reads as reducing.
    now: Filled,
    /// The lock was asked about it as it is `now`.
    judged: bool,
    /// The broker's state count when that was first seen.
    since: Option<u64>,
    /// What was told last, and whether it was cancelled for it.
    said: Option<(Filled, bool)>,
    /// How the order reads in a sentence.
    what: String,
    cancel: Option<Cancel>,
    /// That it opened a position was said: its next part says nothing.
    opened: bool,
    /// That it stays with no fill to explain it was said, and whether another
    /// position was listed then.
    unproven: Option<bool>,
}

impl Watched {
    /// Whether it works on as an entry the lock let go.
    fn let_go(&self) -> bool {
        self.judged && self.now == Filled::Opens && self.cancel.is_none()
    }
}

/// The cancel sent last, until the order is seen reducing again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    Sent,
    /// Taken or refused: a refusal that comes now is another cancel's.
    Answered,
}

/// An order that filled, until the position shows what it did.
#[derive(Debug)]
struct Done {
    id: OrderId,
    what: String,
    side: Side,
    /// What it was let go to open.
    opens: Decimal,
    cancelled: bool,
    let_go: bool,
    /// The broker's state count when it was heard.
    at: Option<u64>,
}

/// One venue's orders that went because they only reduced.
#[derive(Debug, Default)]
pub(super) struct Reducing {
    orders: BTreeMap<OrderId, Watched>,
    /// A fill was reported since the last look.
    filled: bool,
    /// The broker's state count while its position was last in doubt.
    doubt: Option<u64>,
    /// The count when a position was first gone with no fill to show for it, and
    /// whether another one was listed then.
    unproven: Option<(u64, bool)>,
    done: Vec<Done>,
    /// What to say at the next look.
    news: Vec<String>,
}

impl PaperAccount {
    /// Hear one event of the venue shown. An order just placed is remembered
    /// when it only reduces.
    pub(super) fn note_reduction(&mut self, event: &VenueEvent) {
        match event {
            VenueEvent::Placed(order) => {
                self.watch_order(order);
            }
            VenueEvent::Filled(fill) => {
                let at = self.reads();
                let reducing = self.venue.reducing_mut();
                reducing.filled = true;
                let FillRole::Entry(id) = fill.role else {
                    return;
                };
                if let Some(done) = reducing.done.iter_mut().find(|done| done.id == id) {
                    done.at = at;
                } else if let Some(watched) = reducing.orders.get(&id)
                    && !watched.opened
                {
                    reducing.done.push(Done {
                        id,
                        what: watched.what.clone(),
                        side: fill.side,
                        opens: watched.opens,
                        cancelled: watched.cancel.is_some(),
                        let_go: watched.let_go(),
                        at,
                    });
                }
            }
            VenueEvent::Cancelled { order, .. } => {
                let watched = self.venue.reducing_mut().orders.get_mut(&order.id);
                if let Some(cancel) = watched.and_then(|watched| watched.cancel.as_mut()) {
                    *cancel = Cancel::Answered;
                }
            }
            VenueEvent::Rejected(
                RejectReason::Venue {
                    request: Some(VenueRequest::Cancel),
                    ..
                }
                | RejectReason::Unclear {
                    request: VenueRequest::Cancel,
                    ..
                },
            )
            | VenueEvent::Notice(
                VenueNotice::OutcomeUnknown {
                    request: VenueRequest::Cancel,
                    ..
                }
                | VenueNotice::NotSent {
                    request: VenueRequest::Cancel,
                }
                | VenueNotice::CancelNotSent { .. },
            ) => {
                // No event names the order: what still rests is said below.
                let reducing = self.venue.reducing_mut();
                let sent = (reducing.orders.values_mut())
                    .filter(|watched| watched.cancel == Some(Cancel::Sent));
                for watched in sent {
                    watched.cancel = Some(Cancel::Answered);
                    reducing.news.push(format!(
                        "the cancel of {} did not go through: it may still rest and open a position - cancel it in the terminal",
                        watched.what
                    ));
                }
            }
            _ => {}
        }
    }

    /// Order `id` was moved: it counts, or no more, by what it would do now.
    pub(super) fn note_repriced(&mut self, id: OrderId, events: &[VenueEvent]) {
        let moved = events.iter().find_map(|event| match event {
            VenueEvent::Updated(order) if order.id == id => Some(order),
            _ => None,
        });
        if let Some(order) = moved {
            self.watch_order(order);
        }
    }

    fn watch_order(&mut self, order: &Order) {
        let against = (self.venue().position()).filter(|open| open.side != order.side);
        let reduces = against.is_some_and(|open| order.quantity <= open.quantity);
        // A market order fills at the next print: nothing is judged in between.
        let opens = (against.filter(|_| !reduces && order.kind != EntryKind::Market))
            .map(|open| order.quantity - self.kept(open))
            .filter(|opens| *opens < order.quantity);
        let what = self.order_words(order);
        // Beside a close of everything on its way the lock has just let it go as
        // an entry. A broker may tell it late, so there it is asked again.
        let asked = reduces
            && self.reads().is_none()
            && against.is_some_and(|open| self.kept(open).is_zero());
        let orders = &mut self.venue.reducing_mut().orders;
        if (reduces || opens.is_some()) && !order.is_protective() && !order.flat_only {
            let watched = orders.entry(order.id).or_default();
            watched.opens = opens.unwrap_or_default();
            watched.what = what;
            watched.judged = asked;
            watched.now = if asked {
                Filled::Opens
            } else {
                Filled::Reduces
            };
        } else {
            orders.remove(&order.id);
        }
    }

    /// Whether order `id` went because it only reduced, and is judged again once it
    /// does not.
    pub(super) fn rests_as_exit(&self, id: OrderId) -> bool {
        let watched = self.venue.reducing().orders.get(&id);
        watched.is_some_and(|watched| watched.opens.is_zero())
    }

    /// Whether order `id` is judged again once the position is gone.
    pub(super) fn is_watched(&self, id: OrderId) -> bool {
        self.venue.reducing().orders.contains_key(&id)
    }

    /// Before a print: which orders may only reduce now.
    pub(super) fn hold_to_reducing(&mut self) {
        let watched = self.venue.reducing().orders.iter();
        let held = watched.filter(|(id, watched)| {
            if watched.opens.is_zero() {
                self.held(watched)
            } else {
                self.outgrown(**id, watched.opens)
            }
        });
        let orders: Vec<OrderId> = held.map(|(id, _)| *id).collect();
        self.venue.shown_mut().only_reduce(orders);
    }

    /// Whether `watched` may only reduce on the simulator now.
    fn held(&self, watched: &Watched) -> bool {
        self.locks_on() && (!watched.let_go() || self.standing_word().is_err())
    }

    /// Whether resting order `id`, let go to open `opens`, may open more at the
    /// next print, as a close took of the position or is on its way, and a lock
    /// refuses that or has yet to be asked.
    fn outgrown(&self, id: OrderId, opens: Decimal) -> bool {
        let mut resting = self.venue().working_orders().iter();
        let Some(order) = resting.find(|order| order.id == id) else {
            return false;
        };
        let against = (self.venue().position()).filter(|open| open.side != order.side);
        let kept = against.map_or(Decimal::ZERO, |open| self.kept(open));
        let grew = order.quantity.saturating_sub(kept) > opens;
        grew && self.locks_on()
            && (self.locks_beside().is_some()
                || (self.judge_as_entry(order)).is_none_or(|admit| !admit.cut.is_zero()))
    }

    fn locks_on(&self) -> bool {
        self.locks_beside().is_some() || (self.trading_lock()).is_some_and(LockHandle::should_be_on)
    }

    /// How much working `order` would open the other way, when it went because
    /// it only reduced. `None` also while the position is in doubt, and while
    /// the simulator fills it for no more than is open.
    #[must_use]
    pub fn would_open(&self, order: &Order) -> Option<Decimal> {
        let watched = (self.venue.reducing().orders).get(&order.id)?;
        if !watched.opens.is_zero() {
            return None;
        }
        let held = self.reads().is_none() && self.held(watched);
        if held || !self.position_certain() {
            return None;
        }
        match self.filled_whole(order, Decimal::ZERO) {
            Filled::Reduces => None,
            Filled::Turns(opens) => Some(opens),
            Filled::Opens => self.position_proven().then_some(order.quantity),
        }
    }

    /// Once the venue's events are handled: withdraw, or only name, the orders
    /// that no longer just reduce. See the module doc.
    pub(super) fn watch_reductions(&mut self) {
        let mut said = std::mem::take(&mut self.venue.reducing_mut().news);
        said.extend(self.opened());
        self.forget_gone();
        said.extend(self.say_unproven());
        if !self.venue.reducing().orders.is_empty() {
            let (reads, certain) = (self.reads(), self.position_certain());
            let reducing = self.venue.reducing_mut();
            if !certain {
                reducing.doubt = reads;
            } else if (reads.zip(reducing.doubt))
                .is_none_or(|(now, doubt)| now >= doubt + READS_AFTER_DOUBT)
            {
                said.extend(self.act_on_reductions());
            }
        }
        if !said.is_empty() {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: {}", said.join(". ")));
        }
    }

    /// That exits rest with nothing listed they would reduce, and no fill that
    /// closed it: once for each, and again once another position listed beside
    /// them is gone too.
    fn say_unproven(&mut self) -> Option<String> {
        let mut left: Vec<(OrderId, String)> = if self.position_proven() || !self.locks_on() {
            Vec::new()
        } else {
            let orders = self.venue().working_orders().iter();
            let watched = &self.venue.reducing().orders;
            (orders.filter(|order| watched.contains_key(&order.id)))
                .filter(|order| self.filled_whole(order, Decimal::ZERO) == Filled::Opens)
                .map(|order| (order.id, self.order_words(order)))
                .collect()
        };
        let listed = self.venue().position().is_some();
        // Nothing is read while the link or the account is away.
        let reads = self.reads().filter(|_| !self.cannot_write());
        let reducing = self.venue.reducing_mut();
        for (id, watched) in &mut reducing.orders {
            if left.iter().all(|(left, _)| left != id) {
                watched.unproven = None;
            }
        }
        if left.is_empty() {
            reducing.unproven = None;
            return None;
        }
        let since = (reducing.unproven).filter(|(_, beside)| *beside == listed);
        let (since, _) = *reducing.unproven.insert(since.unwrap_or((reads?, listed)));
        if reads? < since + READS_FOR_FILL {
            return None;
        }
        left.retain(|(id, _)| {
            (reducing.orders.get_mut(id))
                .is_some_and(|watched| watched.unproven.replace(listed) != Some(listed))
        });
        if left.is_empty() {
            return None;
        }
        let left: Vec<String> = left.into_iter().map(|(_, what)| what).collect();
        let why = if listed {
            "the terminal lists a position these exits only add to, but no fill shows that theirs closed"
        } else {
            "the terminal lists no position, but no fill shows that it closed"
        };
        Some(format!(
            "{why}: {} stays, as it may be your protection - check the position in the terminal, and cancel by hand what is not needed",
            left.join(", ")
        ))
    }

    /// What there is to say of the orders that filled and left a position on their
    /// side against the lock. A broker's position may show it a read later.
    fn opened(&mut self) -> Vec<String> {
        let done = std::mem::take(&mut self.venue.reducing_mut().done);
        if done.is_empty() {
            return Vec::new();
        }
        let open = (self.venue().position()).map(|open| (open.side, open.quantity));
        let (reads, certain) = (self.reads(), self.position_certain());
        let mut said = Vec::new();
        for order in done {
            if open.is_some_and(|(side, open)| side == order.side && open > order.opens) {
                let late = if order.cancelled {
                    " before its cancel took effect"
                } else {
                    ""
                };
                let why = if order.let_go {
                    said_of(self.standing_word())
                } else {
                    self.against_open()
                };
                if order.cancelled || why.is_some() {
                    let why = why.map_or_else(String::new, |why| format!(" ({})", why.sentence));
                    let orders = &mut self.venue.reducing_mut().orders;
                    if let Some(watched) = orders.get_mut(&order.id) {
                        watched.opened = true;
                    }
                    said.push(format!(
                        "{} filled{late}, and a {} position is open against the trading lock - no close was sent, close it by hand{why}",
                        order.what,
                        if order.side == Side::Buy {
                            "long"
                        } else {
                            "short"
                        },
                    ));
                }
            } else if reads.is_some() && !(certain && reads > order.at.map(|at| at + 1)) {
                self.venue.reducing_mut().done.push(order);
            }
        }
        said
    }

    /// What the lock holds against the position open now, had it been asked for as
    /// one order.
    fn against_open(&self) -> Option<Reason> {
        let entry = self.open_as_entry()?;
        match self.told_lock()?.judge(self.lock_at(), Some(&entry)) {
            Answer::Pass => None,
            Answer::Trim { note, .. } => Some(note),
            Answer::Warn(why) | Answer::Refuse(why) => Some(why),
        }
    }

    /// How many states the broker shown has sent; `None` on the simulator.
    fn reads(&self) -> Option<u64> {
        let shown = self.broker().filter(|_| self.broker_shown());
        shown.map(|broker| broker.state_reads())
    }

    fn forget_gone(&mut self) {
        if self.venue.reducing().orders.is_empty() {
            return;
        }
        let mut here = Vec::new();
        self.venue().in_flight_entries(&mut here);
        here.extend(self.venue().working_orders().iter().map(|order| order.id));
        let reducing = self.venue.reducing_mut();
        reducing.orders.retain(|id, _| here.contains(id));
    }

    /// What there is to say of the orders that changed.
    fn act_on_reductions(&mut self) -> Vec<String> {
        let reads = self.reads();
        let closing = self.closes_in_flight() > 0;
        let proven = self.position_proven();
        let filled = std::mem::take(&mut self.venue.reducing_mut().filled);
        let mut said = Vec::new();
        for order in self.still_working() {
            let Some(opens) = (self.venue.reducing().orders.get(&order.id)).map(|it| it.opens)
            else {
                continue;
            };
            let now = self.filled_whole(&order, opens);
            let what = self.order_words(&order);
            let position = self.venue().position();
            let open = position.map_or(Decimal::ZERO, |open| open.quantity);
            let against = position.is_some_and(|open| open.side != order.side);
            let orders = &mut self.venue.reducing_mut().orders;
            let Some(watched) = orders.get_mut(&order.id) else {
                continue;
            };
            watched.what.clone_from(&what);
            if (closing || !against) && watched.let_go() && now == Filled::Reduces {
                // It was let go as what it is once the close filled, or as what
                // it is until the entry on its way opens something against it.
                continue;
            }
            if watched.now != now {
                watched.judged = false;
            }
            if watched.now != now || filled {
                (watched.now, watched.since) = (now, reads);
            }
            // The broker's position, orders and deals are read one after another.
            let settled = reads.is_none() || watched.since != reads;
            if !settled {
                continue;
            }
            match now {
                Filled::Reduces => {
                    (watched.said, watched.cancel) = (None, None);
                    continue;
                }
                // The simulator fills it for what is open.
                Filled::Turns(_) if reads.is_none() => continue,
                Filled::Opens if !proven => continue,
                Filled::Turns(_) | Filled::Opens => {}
            }
            let judged = std::mem::replace(&mut watched.judged, true);
            let word = if judged {
                self.standing_word()
            } else {
                self.judge_left(&order, now)
            };
            let orders = &mut self.venue.reducing_mut().orders;
            let Some(watched) = orders.get_mut(&order.id) else {
                continue;
            };
            let refused = word.is_err();
            let goes = now == Filled::Opens && !refused && watched.cancel.is_none();
            if goes && !opens.is_zero() {
                // It works on as any entry the lock let go.
                orders.remove(&order.id);
                said.extend(said_of(word).map(|why| nothing_left(&what, &order, &why)));
                continue;
            }
            let Some(why) = said_of(word) else {
                // Locked again, one whose cancel failed is cancelled again.
                if watched.cancel != Some(Cancel::Sent) {
                    watched.said = watched.said.filter(|(_, cancelled)| !cancelled);
                }
                continue;
            };
            let warning = nothing_left(&what, &order, &why);
            let why = why.sentence;
            let act = (now, refused && now == Filled::Opens);
            if watched.said == Some(act) {
                continue;
            }
            watched.said = Some(act);
            match now {
                Filled::Reduces => {}
                Filled::Opens if refused => {
                    watched.cancel = Some(Cancel::Sent);
                    self.cancel_order(order.id);
                    let late = if reads.is_some() {
                        " - the broker may still fill it before the cancel arrives"
                    } else {
                        ""
                    };
                    tracing::warn!(
                        target: "quantick::trading_lock",
                        schema_version = 1_u8,
                        event_code = "TRADING_LOCK_REDUCTION_WITHDRAWN",
                        route = self.route_kind().id(),
                        "{what}: {why}"
                    );
                    said.push(format!(
                        "the trading lock cancels {what}, with nothing left to reduce: {why}{late}"
                    ));
                }
                Filled::Opens => said.push(warning),
                Filled::Turns(opens) => said.push(format!(
                    "{what} is larger than the {} still open: filled whole it opens {} the other way - it stays, as it may be your protection; cancel it or place a smaller one",
                    fmt_decimal(open),
                    fmt_decimal(opens),
                )),
            }
        }
        said
    }

    /// The orders that may still fill later: on the simulator also a market order
    /// whose rest waits for the next print.
    fn still_working(&self) -> Vec<Order> {
        let venue = self.venue();
        let mut orders = venue.working_orders().to_vec();
        if self.reads().is_none() {
            let mut waiting = Vec::new();
            venue.in_flight_entries(&mut waiting);
            let waiting = waiting.into_iter();
            orders.extend(waiting.filter_map(|id| venue.in_flight_entry(id).cloned()));
        }
        orders
    }

    /// The locks' word on `order`, which `now` opens a position, as the entry it
    /// has become at the price it works at: what to say, or the refusal.
    fn judge_left(&mut self, order: &Order, now: Filled) -> Result<Option<Reason>, Reason> {
        let price = (order.price)
            .or_else(|| self.mark_price())
            .unwrap_or_default();
        let admit = self.judge_working(order, price, "")?;
        if now == Filled::Opens {
            let quantity = admit.quantity;
            let events: &[VenueEvent] = &[];
            self.order_became(&admit, Became::Sent { quantity, events });
            if let Some(question) = &admit.question {
                self.queue_lock_question(question);
            }
        }
        Ok(admit.note)
    }

    /// What the lock holds against any entry now: what to say, or the refusal.
    fn standing_word(&self) -> Result<Option<Reason>, Reason> {
        match self.lock_standing() {
            Answer::Pass | Answer::Trim { .. } => Ok(None),
            Answer::Warn(why) => Ok(Some(why)),
            Answer::Refuse(why) => Err(why),
        }
    }

    /// Whether the position and the orders shown are the venue's as they stand:
    /// a broker that would hold an entry for any doubt says so.
    fn position_certain(&self) -> bool {
        let Some(broker) = self.broker().filter(|_| self.broker_shown()) else {
            return true;
        };
        !self.cannot_write() && broker.entry_block().is_none()
    }

    /// Whether fills show how the position shown came about; the simulator's are
    /// its own.
    fn position_proven(&self) -> bool {
        let shown = self.broker().filter(|_| self.broker_shown());
        shown.is_none_or(|broker| broker.position_proven())
    }

    /// What `order` would do, alone, on the position shown; let go to open
    /// `opens`, no more than that is no news.
    fn filled_whole(&self, order: &Order, opens: Decimal) -> Filled {
        let venue = self.venue();
        let mut in_flight = Vec::new();
        venue.in_flight_entries(&mut in_flight);
        // An entry on its way may give it something to reduce.
        let opens_first = (in_flight.into_iter())
            .filter_map(|id| venue.in_flight_entry(id))
            .any(|entry| entry.side != order.side);
        if order.quantity <= Decimal::ZERO || opens_first {
            return Filled::Reduces;
        }
        // What is open on its side already it may have opened itself.
        let within = |held: Decimal| order.quantity.saturating_add(held) <= opens;
        match venue.position() {
            None if within(Decimal::ZERO) => Filled::Reduces,
            None => Filled::Opens,
            Some(open) if open.side == order.side && within(open.quantity) => Filled::Reduces,
            Some(open) if open.side == order.side => Filled::Opens,
            Some(open) if order.quantity - open.quantity > opens => {
                Filled::Turns(order.quantity - open.quantity)
            }
            Some(_) => Filled::Reduces,
        }
    }

    /// `order #5 (sell 4 @ 105)`, by the broker's ticket where it has one.
    fn order_words(&self, order: &Order) -> String {
        let at = (order.price).map_or(String::new(), |price| {
            format!(" @ {}", self.prices().average(price))
        });
        format!(
            "order #{} ({} {}{at})",
            self.venue_ref(BracketTarget::Order(order.id))
                .unwrap_or(order.id.0),
            side_word(order.side),
            fmt_decimal(order.quantity)
        )
    }
}

/// What is said of `order`, `what` in words, that a lock only warns of.
fn nothing_left(what: &str, order: &Order, why: &Reason) -> String {
    format!(
        "lock warning - {what} has nothing left to reduce and would open {}: {}",
        fmt_decimal(order.quantity),
        why.sentence,
    )
}

/// What a lock's word says, a refusal or not.
fn said_of(word: Result<Option<Reason>, Reason>) -> Option<Reason> {
    word.unwrap_or_else(Some)
}

#[cfg(test)]
#[path = "reducing_tests.rs"]
mod tests;
