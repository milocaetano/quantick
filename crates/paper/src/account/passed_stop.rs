//! An entry whose stop the price had already passed when it filled.
//!
//! The simulator drops such a stop, so these contracts would stay open with
//! none. The account closes them at the next print and says why. That close is
//! sent only when the print arrives, for what the closes and opposite orders
//! sent meanwhile do not take off: a trader or an armed strategy getting out at
//! the same moment closes once, and never lands on the other side. An add sent
//! meanwhile joins the position first, so the two share their average price.

use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, CancelReason, CloseAmount, ClosedTrade, ExitPart, ExitReason, Fill,
    FillRole, OcoId, Order, OrderId, OrderRole, VenueEvent,
};
use rust_decimal::Decimal;

use super::{PaperAccount, ToastKind};
use crate::format::{exit_reason_word, fmt_decimal};

/// What stands before a print that may fill an entry with a stop.
pub(super) struct Before {
    entries: Vec<(OrderId, Bracket)>,
    walk: Walk,
    /// The open position's protection.
    held: Bracket,
}

/// The position followed fill by fill.
#[derive(Default)]
struct Walk {
    side: Option<Side>,
    open: Decimal,
    /// Of those, the contracts open before the print.
    held: Decimal,
    /// Contracts that were given a stop still ahead of the price.
    stopped: Decimal,
    /// Contracts whose stop or target stands.
    fitted: Decimal,
    /// The stops those of this print came with.
    stops: Vec<Decimal>,
    /// Contracts whose stop the price had passed at their fill.
    lost: Decimal,
    /// The parts those contracts came with.
    parts: Vec<ExitPart>,
}

/// What a print left without the stop it was sent with.
pub(super) struct Passed {
    walk: Walk,
    held: Bracket,
    /// The targets this print left working.
    targets: Vec<OrderId>,
}

/// Whether a stop at `level` still protects a `side` position at `price`.
fn ahead(side: Side, level: Decimal, price: Decimal) -> bool {
    match side {
        Side::Buy => level < price,
        Side::Sell => level > price,
    }
}

fn has_stop(part: &ExitPart) -> bool {
    part.stop_loss.is_some()
}

fn has_exit(part: &ExitPart) -> bool {
    !part.is_empty()
}

/// How much of `total` the parts of `bracket` that pass `counts` take.
fn covered(bracket: &Bracket, total: Decimal, counts: fn(&ExitPart) -> bool) -> Decimal {
    (bracket.parts())
        .filter(|part| counts(part))
        .map(|part| part.quantity.unwrap_or(total))
        .fold(Decimal::ZERO, Decimal::saturating_add)
        .min(total)
}

impl Before {
    pub(super) fn after(mut self, events: &[VenueEvent]) -> Option<Passed> {
        for event in events {
            if let VenueEvent::Filled(fill) = event {
                let bracket = (self.entries.iter())
                    .find(|(id, _)| fill.role == FillRole::Entry(*id))
                    .map(|(_, bracket)| bracket);
                self.walk.fill(fill, bracket);
            }
        }
        let targets = events.iter().filter_map(|event| match event {
            VenueEvent::Placed(leg) if leg.role == OrderRole::TakeProfit => Some(leg.id),
            _ => None,
        });
        (self.walk.lost > Decimal::ZERO).then(|| Passed {
            walk: self.walk,
            held: self.held,
            targets: targets.collect(),
        })
    }
}

impl Walk {
    fn fill(&mut self, fill: &Fill, bracket: Option<&Bracket>) {
        let mut opens = fill.quantity;
        if self.side.is_some_and(|side| side != fill.side) {
            // A close takes the contracts that lost their stop first.
            let leaves = opens.min(self.open);
            opens -= leaves;
            self.open -= leaves;
            self.lost = match fill.role {
                // Their own stops and targets are gone: these take the others.
                FillRole::StopLoss | FillRole::TakeProfit => self.lost.min(self.open),
                _ => (self.lost - leaves).max(Decimal::ZERO),
            };
            if fill.role == FillRole::StopLoss {
                // It took its own contracts, not those that stay.
                self.stopped = (self.stopped - leaves).max(Decimal::ZERO);
            }
            if matches!(fill.role, FillRole::StopLoss | FillRole::TakeProfit) {
                self.fitted = (self.fitted - leaves).max(Decimal::ZERO);
            }
            self.stopped = self.stopped.min(self.open - self.lost);
            self.fitted = self.fitted.min(self.open - self.lost);
            self.held = self.held.min(self.open - self.lost);
        }
        if opens <= Decimal::ZERO {
            return;
        }
        if self.open == Decimal::ZERO {
            *self = Self {
                side: Some(fill.side),
                ..Self::default()
            };
        }
        self.open = self.open.saturating_add(opens);
        for part in bracket.map_or_else(Vec::new, |bracket| bracket.fitted_parts(opens)) {
            let Some(quantity) = part.quantity else {
                continue;
            };
            let Some(stop) = part.stop_loss else {
                self.fitted += quantity;
                continue;
            };
            // A stop exactly at the fill stays: the simulator keeps it.
            if stop == fill.price || ahead(fill.side, stop, fill.price) {
                self.stopped += quantity;
                self.fitted += quantity;
                self.stops.push(stop);
            } else {
                self.lost += quantity;
                self.parts.push(part);
            }
        }
    }
}

impl PaperAccount {
    /// Taken before a print: `None` unless it fills a market entry with a stop
    /// on the simulator. A resting entry fills on the far side of its stop, and
    /// a broker refuses a passed one itself.
    pub(super) fn before_print(&self) -> Option<Before> {
        if self.broker_shown() {
            return None;
        }
        let venue = self.venue();
        let mut queued = Vec::new();
        venue.in_flight_entries(&mut queued);
        if queued.is_empty() {
            return None;
        }
        let entries: Vec<_> = (queued.into_iter())
            .filter_map(|id| venue.in_flight_entry(id))
            .chain(venue.working_orders())
            .filter(|order| order.bracket.parts().any(|part| part.stop_loss.is_some()))
            .map(|order| (order.id, order.bracket))
            .collect();
        if entries.is_empty() {
            return None;
        }
        let position = venue.position();
        let held = position.map_or_else(Bracket::none, |open| self.position_bracket(open));
        let walk = position.map_or_else(Walk::default, |open| Walk {
            side: Some(open.side),
            open: open.quantity,
            held: open.quantity,
            // Those of the print before, about to close.
            lost: self.passed_stop.min(open.quantity),
            stopped: if open.stop_loss.is_some() {
                open.quantity
            } else {
                covered(&held, open.quantity, has_stop)
            },
            fitted: covered(&held, open.quantity, has_exit),
            ..Walk::default()
        });
        Some(Before {
            entries,
            walk,
            held,
        })
    }

    /// The ladder legs a print at `price` reaches.
    fn legs_reached(&self, price: Decimal) -> impl Iterator<Item = &Order> {
        let venue = self.venue();
        let (side, costs) = (venue.position().map(|open| open.side), venue.book().costs());
        (venue.working_orders().iter()).filter(move |leg| {
            let (Some(side), Some(level)) = (side, leg.price) else {
                return false;
            };
            match leg.role {
                OrderRole::StopLoss => !ahead(side, level, price),
                OrderRole::TakeProfit => costs.limit_reached(leg.side, level, price),
                OrderRole::Entry => false,
            }
        })
    }

    /// Leave to a ladder part that fires at `price` the contracts it covers too.
    pub(super) fn leave_to_ladder(&mut self, price: Decimal) {
        let Some((part, covered)) = self.passed_on else {
            return;
        };
        if self.legs_reached(price).any(|leg| leg.oco == Some(part)) {
            self.passed_stop = (self.passed_stop - covered).max(Decimal::ZERO);
        }
    }

    /// Send the close [`Self::close_passed_stop`] left for the print at `price`,
    /// less what is already on its way to close. It asks no lock.
    pub(super) fn send_passed_close(&mut self, price: Decimal) {
        if self.passed_stop.is_zero() || self.broker_shown() {
            return;
        }
        let venue = self.venue();
        let Some(open) = venue.position() else {
            return;
        };
        let out = open.side.opposite();
        // The position's own exits come before anything queued, and what a queued
        // entry then opens is not this close's to take.
        let costs = venue.book().costs();
        let stopped = |level| !ahead(open.side, level, price);
        let taken = |level| costs.limit_reached(out, level, price);
        let stays = if open.stop_loss.is_some_and(stopped) || open.take_profit.is_some_and(taken) {
            Decimal::ZERO
        } else {
            (self.legs_reached(price)).fold(open.quantity, |stays, leg| stays - leg.quantity)
        };
        let mut queued = Vec::new();
        venue.in_flight_entries(&mut queued);
        let opposite = (queued.into_iter())
            .filter_map(|id| venue.in_flight_entry(id))
            .filter(|order| order.side == out)
            .map(|order| order.quantity);
        let leaving = opposite.fold(venue.closing(), Decimal::saturating_add);
        let left = self.passed_stop.min(stays) - leaving;
        self.passed_stop = left.max(Decimal::ZERO);
        if left > Decimal::ZERO {
            let events = self.venue.shown_mut().close(CloseAmount::Partial(left));
            self.handle_events(events);
        }
    }

    /// Have the next print close what `passed` left without its stop.
    pub(super) fn close_passed_stop(&mut self, passed: Option<Passed>) {
        if self.broker_shown() {
            return;
        }
        self.passed_stop = Decimal::ZERO;
        self.passed_on = None;
        let Some(passed) = passed else {
            return;
        };
        let Some(open) = self.venue().position().map(|open| open.quantity) else {
            return;
        };
        let lost = passed.walk.lost.min(open);
        let events = self.keep_the_rest(&passed, open - lost);
        let one_stop = (events.iter()).any(|event| {
            matches!(
                event,
                VenueEvent::Cancelled {
                    reason: CancelReason::BracketReplaced,
                    ..
                }
            )
        });
        let position = self.venue().position();
        let now = position.map_or_else(Bracket::none, |open| self.position_bracket(open));
        let aims = |bracket: &Bracket| bracket.parts().any(|part| part.take_profit.is_some());
        let rest = match now.stop_loss().filter(|_| one_stop) {
            Some(stop) => format!(
                ". The rest has one stop at {} and no ladder now",
                fmt_decimal(stop)
            ),
            None if passed.walk.held > Decimal::ZERO && aims(&passed.held) && !aims(&now) => {
                ". The rest has no target now".to_owned()
            }
            None => String::new(),
        };
        self.handle_events(events);
        self.passed_stop = lost;
        self.passed_on = self.stretched_over(passed.walk.fitted);
        let (route, quantity) = (self.route_kind(), fmt_decimal(lost));
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "ENTRY_STOP_ALREADY_PASSED",
            route = route.id(),
            symbol = %self.symbol,
            quantity = %quantity,
            "the price had passed the stop when the entry filled; closing at the next print"
        );
        self.say(
            ToastKind::Note,
            format!(
                "{}: the price had passed the stop when the order filled - closing {quantity} now{rest}",
                route.word()
            ),
        );
    }

    /// The simulator gives the last part of an entry what the dropped parts leave.
    /// That part, and how many contracts it covers beyond the `fitted`.
    fn stretched_over(&self, fitted: Decimal) -> Option<(OcoId, Decimal)> {
        let venue = self.venue();
        let open = venue.position()?;
        let mut legs = venue.working_orders().iter();
        let last = legs.rfind(|leg| leg.role != OrderRole::Entry)?.oco?;
        let all = covered(&self.position_bracket(open), open.quantity, has_exit);
        (all > fitted).then(|| (last, all - fitted))
    }

    /// Take the targets of the contracts that go, and leave the `rest` with the
    /// protection it had: an add's parts are spread over the whole position. The
    /// target of a plain add stays on a held ladder: taking it off would take
    /// the ladder's legs too.
    fn keep_the_rest(&mut self, passed: &Passed, rest: Decimal) -> Vec<VenueEvent> {
        let Passed {
            walk,
            held,
            targets,
        } = passed;
        let (Some(side), Some(price)) = (walk.side, self.venue.mark_price()) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for part in walk.parts.iter().filter(|part| part.take_profit.is_some()) {
            let legs = self.venue().working_orders();
            let stops = |oco| {
                (legs.iter()).any(|other| other.role == OrderRole::StopLoss && other.oco == oco)
            };
            let stray = (legs.iter())
                .filter(|leg| targets.contains(&leg.id) && leg.price == part.take_profit)
                .filter(|leg| !stops(leg.oco))
                .max_by_key(|leg| Some(leg.quantity) == part.quantity);
            if let Some(id) = stray.map(|leg| leg.id) {
                events.extend(self.venue.shown_mut().cancel(id));
            }
        }
        let Some(open) = self.venue().position() else {
            return events;
        };
        if rest <= Decimal::ZERO {
            // Nor does an add that joins before the close take over a target.
            if open.take_profit.is_some() {
                let none = Bracket::none();
                events
                    .extend((self.venue.shown_mut()).amend_bracket(BracketTarget::Position, none));
            }
            return events;
        }
        let now = self.position_bracket(open);
        let stopped = if open.stop_loss.is_some() {
            rest
        } else {
            covered(&now, rest, has_stop)
        };
        let keep = if stopped < walk.stopped.min(rest) {
            // The simulator gives a position no ladder, so one stop covers it
            // all: the nearest of those that stand, stood before the print or came
            // with an entry of this print.
            let stops = now.parts().chain(held.parts());
            let stops = (stops.filter_map(|part| part.stop_loss))
                .chain(walk.stops.iter().copied())
                .filter(|stop| ahead(side, *stop, price));
            let nearest = match side {
                Side::Buy => stops.max(),
                Side::Sell => stops.min(),
            };
            nearest.map(|stop| (Some(stop), open.take_profit))
        } else if rest <= walk.held && !held.is_laddered() && !now.is_laddered() {
            Some((held.stop_loss(), held.take_profit()))
        } else {
            None
        };
        let now = (open.stop_loss, open.take_profit);
        if let Some((stop, target)) = keep.filter(|keep| *keep != now) {
            // A target the price stands on would refuse the stop beside it.
            let target = target.filter(|target| ahead(side.opposite(), *target, price));
            let keep = Bracket::whole(stop, target);
            events.extend((self.venue.shown_mut()).amend_bracket(BracketTarget::Position, keep));
        }
        events
    }

    /// Why `trade` closed, in the words of its toast.
    pub(super) fn exit_words(&self, trade: &ClosedTrade) -> String {
        if trade.exit_reason == ExitReason::Manual && trade.quantity == self.passed_stop {
            "stop already passed at the fill".to_owned()
        } else {
            exit_reason_word(trade.exit_reason)
        }
    }
}
