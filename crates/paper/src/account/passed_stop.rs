//! An entry whose stop the price had already passed when it filled.
//!
//! The simulator drops such a stop, so these contracts would stay open with
//! none. The account closes them at the next print and says why; an armed
//! strategy answers its own entry the same way, and whichever close comes
//! second finds nothing left to do.

use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, ClosedTrade, ExitPart, ExitReason, Fill, FillRole,
    OrderId, OrderRole, VenueEvent,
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
    /// Contracts whose stop the price had passed at their fill.
    lost: Decimal,
    /// The parts those contracts came with.
    parts: Vec<ExitPart>,
}

/// What a print left without the stop it was sent with.
pub(super) struct Passed {
    walk: Walk,
    held: Bracket,
}

/// Whether a stop at `level` still protects a `side` position at `price`.
fn ahead(side: Side, level: Decimal, price: Decimal) -> bool {
    match side {
        Side::Buy => level < price,
        Side::Sell => level > price,
    }
}

/// How much of `total` the parts of `bracket` stop.
fn covered(bracket: &Bracket, total: Decimal) -> Decimal {
    let stopped = (bracket.parts()).filter(|part| part.stop_loss.is_some());
    stopped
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
        (self.walk.lost > Decimal::ZERO).then_some(Passed {
            walk: self.walk,
            held: self.held,
        })
    }
}

impl Walk {
    fn fill(&mut self, fill: &Fill, bracket: Option<&Bracket>) {
        let mut opens = fill.quantity;
        if self.side.is_some_and(|side| side != fill.side) {
            // What leaves is taken from the contracts without their stop first.
            let leaves = opens.min(self.open);
            opens -= leaves;
            self.open -= leaves;
            self.lost = (self.lost - leaves).max(Decimal::ZERO);
            self.stopped = self.stopped.min(self.open - self.lost);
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
            let (Some(stop), Some(quantity)) = (part.stop_loss, part.quantity) else {
                continue;
            };
            // A stop exactly at the fill stays: the simulator keeps it.
            if stop == fill.price || ahead(fill.side, stop, fill.price) {
                self.stopped += quantity;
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
            stopped: if open.stop_loss.is_some() {
                open.quantity
            } else {
                covered(&held, open.quantity)
            },
            ..Walk::default()
        });
        Some(Before {
            entries,
            walk,
            held,
        })
    }

    /// Close what `passed` left without its stop at the next print. It asks no
    /// lock and waits for nothing.
    pub(super) fn close_passed_stop(&mut self, passed: Option<Passed>) {
        self.passed_stop = Decimal::ZERO;
        let Some(Passed { walk, held }) = passed else {
            return;
        };
        let Some(open) = self.venue().position().map(|open| open.quantity) else {
            return;
        };
        let lost = walk.lost.min(open);
        let events = self.keep_the_rest(&walk, &held, open - lost);
        self.handle_events(events);
        let events = self.venue.shown_mut().close(CloseAmount::Partial(lost));
        self.handle_events(events);
        self.passed_stop = lost;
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
                "{}: the price had passed the stop when the order filled - closing {quantity} now",
                route.word()
            ),
        );
    }

    /// Take the targets of the contracts that go, and leave the `rest` with the
    /// protection it had: an add's parts are spread over the whole position.
    fn keep_the_rest(&mut self, walk: &Walk, held: &Bracket, rest: Decimal) -> Vec<VenueEvent> {
        let (Some(side), Some(price)) = (walk.side, self.venue.mark_price()) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for target in walk.parts.iter().filter_map(|part| part.take_profit) {
            let legs = self.venue().working_orders();
            let stray = legs.iter().find(|leg| {
                leg.role == OrderRole::TakeProfit
                    && leg.price == Some(target)
                    && !(legs.iter())
                        .any(|other| other.role == OrderRole::StopLoss && other.oco == leg.oco)
            });
            if let Some(id) = stray.map(|leg| leg.id) {
                events.extend(self.venue.shown_mut().cancel(id));
            }
        }
        let Some(open) = self.venue().position().filter(|_| rest > Decimal::ZERO) else {
            return events;
        };
        let now = self.position_bracket(open);
        let stopped = if open.stop_loss.is_some() {
            rest
        } else {
            covered(&now, rest)
        };
        let keep = if stopped < walk.stopped.min(rest) {
            // The simulator gives a position no ladder, so one stop covers it
            // all: the nearest, so no contract has a farther one than it had.
            let stops = now.parts().chain(held.parts());
            let stops =
                (stops.filter_map(|part| part.stop_loss)).filter(|stop| ahead(side, *stop, price));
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
