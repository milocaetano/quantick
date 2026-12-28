//! The orders that went without a word of the trading lock because they only
//! reduced the position, and what becomes of them once they no longer do.
//!
//! Contract: an order counts while it works when it alone took off no more than
//! was open as it was placed or last moved. Other orders and closes on their way
//! do not matter. One that alone would have opened went as an entry and does
//! not count. While the lock refuses every entry, in refuse mode:
//! - With nothing left to reduce it is cancelled, and that is said. A broker may
//!   fill it before the cancel arrives, or refuse the cancel: that is said when
//!   it happens, and nothing is sent to close what it opened.
//! - On the simulator it fills for no more than is open.
//! - At a broker, no order can be made smaller and it may be the only stop: one
//!   larger than what is still open stays, and what it would open is said,
//!   again when that changes. The lock can be passed by that difference, and
//!   by two orders that are larger only together: of those nothing is said.
//!
//! In warn mode nothing is cancelled: it is only said. At a broker all of it
//! waits for a second read that shows the same with no fill in between, and
//! nothing happens while the position or an order there is in doubt. Not known
//! here, and so left alone: orders resting since before a restart, or since the
//! broker served another chart, and one whose answer was lost and that the
//! broker showed later.

use std::collections::BTreeMap;

use quantick_engine::Side;
use quantick_trading::{
    BracketTarget, FillRole, Order, OrderId, RejectReason, VenueEvent, VenueNotice, VenueRequest,
};
use rust_decimal::Decimal;

use super::{PaperAccount, fmt_decimal, side_word};
use crate::order_gate::NO_ANSWER;
use crate::trading_lock::{Answer, LockMode};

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
    now: Filled,
    /// The broker's state count when that was first seen.
    since: Option<u64>,
    /// What was told last, and whether it was cancelled for it.
    said: Option<(Filled, bool)>,
    /// How the order reads in a sentence.
    what: String,
    cancel: Option<Cancel>,
    /// That it opened a position was said: its next part says nothing.
    opened: bool,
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
    cancelled: bool,
    /// The broker's state count when it was heard.
    at: Option<u64>,
}

/// One venue's orders that went because they only reduced.
#[derive(Debug, Default)]
pub(super) struct Reducing {
    orders: BTreeMap<OrderId, Watched>,
    /// A fill was reported since the last look.
    filled: bool,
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
                        cancelled: watched.cancel.is_some(),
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
        let what = self.order_words(order);
        let orders = &mut self.venue.reducing_mut().orders;
        if reduces && !order.is_protective() && !order.flat_only {
            orders.entry(order.id).or_default().what = what;
        } else {
            orders.remove(&order.id);
        }
    }

    /// Before a print: which orders may only reduce now.
    pub(super) fn hold_to_reducing(&mut self) {
        let mut orders = Vec::new();
        if !self.venue.reducing().orders.is_empty() && self.refuses_entries() {
            orders.extend(self.venue.reducing().orders.keys());
        }
        self.venue.shown_mut().only_reduce(orders);
    }

    /// How much working `order` would open the other way, when it went because
    /// it only reduced. `None` also while the position is in doubt, and while
    /// the simulator fills it for no more than is open.
    #[must_use]
    pub fn would_open(&self, order: &Order) -> Option<Decimal> {
        (self.venue.reducing().orders).get(&order.id)?;
        let held = self.reads().is_none() && self.refuses_entries();
        if held || !self.position_certain() {
            return None;
        }
        match self.filled_whole(order) {
            Filled::Reduces => None,
            Filled::Turns(opens) => Some(opens),
            Filled::Opens => Some(order.quantity),
        }
    }

    /// Once the venue's events are handled: withdraw, or only name, the orders
    /// that no longer just reduce. See the module doc.
    pub(super) fn watch_reductions(&mut self) {
        let mut said = std::mem::take(&mut self.venue.reducing_mut().news);
        said.extend(self.opened());
        self.forget_gone();
        if !self.venue.reducing().orders.is_empty() && self.position_certain() {
            said.extend(self.act_on_reductions());
        }
        if !said.is_empty() {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: {}", said.join(". ")));
        }
    }

    /// What there is to say of the orders that filled and left a position on their
    /// side while no entries go. A broker's position may show it a read later.
    fn opened(&mut self) -> Vec<String> {
        let done = std::mem::take(&mut self.venue.reducing_mut().done);
        if done.is_empty() {
            return Vec::new();
        }
        let stands = matches!(self.lock_standing(), Answer::Warn(_) | Answer::Refuse(_));
        let side = self.venue().position().map(|open| open.side);
        let (reads, certain) = (self.reads(), self.position_certain());
        let mut said = Vec::new();
        for order in done {
            if side == Some(order.side) {
                let late = if order.cancelled {
                    " before its cancel took effect"
                } else {
                    ""
                };
                if stands {
                    let orders = &mut self.venue.reducing_mut().orders;
                    if let Some(watched) = orders.get_mut(&order.id) {
                        watched.opened = true;
                    }
                    said.push(format!(
                        "{} filled{late}, and a {} position is open while no entries go - no close was sent, close it by hand",
                        order.what,
                        side_word(order.side),
                    ));
                }
            } else if reads.is_some() && !(certain && reads > order.at.map(|at| at + 1)) {
                self.venue.reducing_mut().done.push(order);
            }
        }
        said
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
        let refuses = self.refuses_entries();
        let reads = self.reads();
        let filled = std::mem::take(&mut self.venue.reducing_mut().filled);
        let why = match self.lock_standing() {
            Answer::Pass | Answer::Trim { .. } => None,
            Answer::Warn(why) | Answer::Refuse(why) => Some(why.sentence),
        };
        let (mut said, mut withdrawn) = (Vec::new(), Vec::new());
        for order in self.venue().working_orders().to_vec() {
            let now = self.filled_whole(&order);
            let what = self.order_words(&order);
            let open = (self.venue().position()).map_or(Decimal::ZERO, |open| open.quantity);
            let orders = &mut self.venue.reducing_mut().orders;
            let Some(watched) = orders.get_mut(&order.id) else {
                continue;
            };
            watched.what.clone_from(&what);
            if watched.now != now || filled {
                (watched.now, watched.since) = (now, reads);
            }
            // The broker's position, orders and deals are read one after another.
            let settled = reads.is_none() || watched.since != reads;
            if !settled {
                continue;
            }
            if now == Filled::Reduces {
                (watched.said, watched.cancel) = (None, None);
            }
            let Some(why) = why.as_ref() else {
                // Locked again, one whose cancel failed is cancelled again.
                if watched.cancel != Some(Cancel::Sent) {
                    watched.said = watched.said.filter(|(_, cancelled)| !cancelled);
                }
                continue;
            };
            let act = (now, refuses && now == Filled::Opens);
            if watched.said == Some(act) {
                continue;
            }
            watched.said = Some(act);
            match now {
                Filled::Reduces => {}
                Filled::Opens if refuses => {
                    watched.cancel = Some(Cancel::Sent);
                    self.cancel_order(order.id);
                    withdrawn.push(what);
                }
                Filled::Opens => said.push(format!(
                    "lock warning - {what} has nothing left to reduce and would open {}: {why}",
                    fmt_decimal(order.quantity),
                )),
                // The simulator fills it for what is open.
                Filled::Turns(_) if refuses && reads.is_none() => {}
                Filled::Turns(opens) => said.push(format!(
                    "{what} is larger than the {} still open: filled whole it opens {} the other way - it stays, as it may be your protection; cancel it or place a smaller one",
                    fmt_decimal(open),
                    fmt_decimal(opens),
                )),
            }
        }
        if let (Some(why), false) = (why, withdrawn.is_empty()) {
            let what = withdrawn.join(", ");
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
                "{what}"
            );
            said.push(format!(
                "the trading lock cancels {what}, with nothing left to reduce: {why}{late}"
            ));
        }
        said
    }

    /// The simulator did not fill `order`, a rest that would have opened.
    pub(super) fn note_rest_cancelled(&mut self, order: &Order) {
        let what = self.order_words(order);
        self.venue.reducing_mut().news.push(format!(
            "the trading lock cancelled {what}, with nothing left to reduce"
        ));
    }

    /// Whether the lock refuses every entry now, in refuse mode alone, or has no
    /// answer to go by though it should be on.
    fn refuses_entries(&self) -> bool {
        match self.lock_standing() {
            Answer::Refuse(_) if crate::broken::is("native leaves exits resting") => false,
            Answer::Refuse(why) => self.lock_mode() == LockMode::Refuse || why.rule == NO_ANSWER,
            _ => false,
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

    /// What `order` would do, alone, on the position shown.
    fn filled_whole(&self, order: &Order) -> Filled {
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
        match venue.position().filter(|open| open.side != order.side) {
            None => Filled::Opens,
            Some(open) if order.quantity > open.quantity => {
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

#[cfg(test)]
#[path = "reducing_tests.rs"]
mod tests;
