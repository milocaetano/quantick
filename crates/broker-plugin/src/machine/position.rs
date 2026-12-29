//! What is known of the net position.
//!
//! A complete snapshot sets it: orders and position are of one moment there. A
//! position line alone only shows that they disagree, and asks for a snapshot:
//! its fill may still be on its way.
//!
//! Without a `net`, or after a line that was refused, nobody knows it. The book
//! then holds none and the old one is kept aside, until a complete snapshot has
//! a `net` again.

use quantick_engine::Side;
use quantick_plugin_protocol::PositionReport;
use quantick_trading::{Position, VenueEvent, VenueNotice, signed_points};
use rust_decimal::Decimal;

use super::{PluginCore, is_recent};

const CLOSED_ELSEWHERE: &str = "no fill explains it; price estimated here";

impl PluginCore {
    /// Another symbol or account: nothing is known of its position yet.
    pub(super) fn forget_position(&mut self) {
        self.book.set_position(None);
        self.baselined = false;
        self.unknown = false;
        self.last_known = None;
        self.estimated = false;
        self.inferred = false;
        self.proven = false;
    }

    /// Nobody knows the position any more: never the old number, never zero.
    pub(super) fn refuse_position(&mut self) {
        if !std::mem::replace(&mut self.unknown, true) {
            self.last_known = self.book.take_position();
        }
    }

    /// A position line outside a snapshot.
    pub(super) fn on_position(&mut self, said: &PositionReport) {
        self.note_net(said);
        if Some(said.symbol.as_str()) != self.symbol() {
            return;
        }
        match said.net {
            None => self.refuse_position(),
            Some(net) if net != self.booked() => self.disagree(),
            Some(_) => {
                if self.estimated {
                    self.take_average(said);
                }
                if said.inferred != self.inferred {
                    // The next snapshot says which; until then it is not stated.
                    self.inferred = true;
                    self.recount = true;
                }
            }
        }
    }

    /// The plugin said another position than the one shown, or a fill, so that is not
    /// current: entries wait, and the next complete snapshot is taken as it is.
    pub(super) fn disagree(&mut self) {
        if let Some(session) = &mut self.session {
            session.read = false;
        }
    }

    /// The position of a complete snapshot, and whether that settles it. One that
    /// no fill explains is taken from the second witness on, the first being a
    /// position line or a snapshot: the fill may be a line behind.
    pub(super) fn take_net(&mut self, said: &PositionReport, events: &mut Vec<VenueEvent>) -> bool {
        let Some(net) = said.net else {
            self.refuse_position();
            return true;
        };
        self.state_reads = self.state_reads.saturating_add(1);
        let current = self.is_read() && !self.unknown;
        let stated = !said.inferred && !net.is_zero();
        if std::mem::take(&mut self.unknown) {
            let last = self.last_known.take();
            self.book.set_position(last);
        }
        if !std::mem::replace(&mut self.baselined, true) {
            self.start_from(net, said.avg_price);
            self.estimated |= said.inferred && !net.is_zero();
            self.proven = stated;
            if !net.is_zero() || self.own != 0 {
                events.push(self.adopted(net));
            }
        } else if net != self.booked() {
            if current {
                return false;
            }
            // The broker may lag, so no result is counted from it.
            self.estimated |= said.inferred;
            self.move_unexplained(net, said.avg_price, events);
            self.take_average(said);
            self.estimated |= said.inferred && !net.is_zero();
            self.proven = false;
        } else {
            self.take_average(said);
            // What was proven before a loss is not after it.
            self.proven = stated || (self.proven && current);
        }
        self.inferred = said.inferred;
        true
    }

    /// The entry price of a position both sides agree on, if the plugin gave it.
    fn take_average(&mut self, said: &PositionReport) {
        if let (Some(average), Some(open)) = (said.avg_price, self.book.position_mut()) {
            open.avg_price = average;
            self.estimated = said.inferred;
        }
    }

    /// The net position the book holds, bought positive.
    fn booked(&self) -> Decimal {
        (self.book.position()).map_or(Decimal::ZERO, |open| match open.side {
            Side::Buy => open.quantity,
            Side::Sell => -open.quantity,
        })
    }

    fn adopted(&self, net: Decimal) -> VenueEvent {
        let orders = self.own;
        VenueEvent::Notice(VenueNotice::AdoptedAtConnect { net, orders })
    }

    /// The best recent price for something the plugin gave none for, 0 without.
    fn estimate(&self) -> Decimal {
        let Some(now_ms) = self.clock else {
            return Decimal::ZERO;
        };
        let heard = self.mark_heard_ms.filter(|at| is_recent(*at, now_ms));
        let mark = heard.and(self.mark_price());
        self.recent_quote(now_ms).or(mark).unwrap_or(Decimal::ZERO)
    }

    /// Take `net` as the position, with no history.
    fn start_from(&mut self, net: Decimal, average: Option<Decimal>) {
        self.estimated = !net.is_zero() && average.is_none();
        let price = average.unwrap_or_else(|| self.estimate());
        let position = Position {
            side: if net > Decimal::ZERO {
                Side::Buy
            } else {
                Side::Sell
            },
            quantity: net.abs(),
            avg_price: price,
            opened_ms: self.mark.as_ref().map_or(0, |mark| mark.timestamp_ms),
            opened_agg_id: self.mark.as_ref().map_or(0, |mark| mark.agg_id),
            low_price: price,
            high_price: price,
            stop_loss: None,
            take_profit: None,
            origin: None,
        };
        self.book.set_position((!net.is_zero()).then_some(position));
    }

    /// Bring the book to `net` without a fill to book it by: said, and never a
    /// round trip.
    fn move_unexplained(
        &mut self,
        net: Decimal,
        average: Option<Decimal>,
        events: &mut Vec<VenueEvent>,
    ) {
        let price = self.estimate();
        let booked = self.booked();
        let same_side = net.is_zero() || (net > Decimal::ZERO) == (booked > Decimal::ZERO);
        // One on the other side closed all there was.
        let kept = if same_side { net.abs() } else { Decimal::ZERO };
        let gone = booked.abs().saturating_sub(kept);
        let reduced = gone > Decimal::ZERO;
        if reduced && let Some(open) = self.book.position_mut() {
            let priced = !self.estimated && !price.is_zero();
            events.push(VenueEvent::Notice(VenueNotice::UnattributedClose {
                side: open.side.opposite(),
                volume: gone,
                price,
                reason: CLOSED_ELSEWHERE.to_owned(),
                pnl_points: priced.then(|| signed_points(open.side, open.avg_price, price, gone)),
            }));
            open.quantity = kept;
        }
        if net.is_zero() {
            self.book.set_position(None);
            self.estimated = false;
        } else if !(reduced && same_side) {
            self.start_from(net, average);
            events.push(self.adopted(net));
        }
    }

    /// The chart's price, for how far the position ran. One opened before any
    /// price was known starts from the first.
    pub(super) fn observe(&mut self, price: Decimal) {
        if self.estimated
            && let Some(open) = self.book.position_mut()
            && open.avg_price.is_zero()
        {
            (open.avg_price, open.low_price, open.high_price) = (price, price, price);
        }
        self.book.observe(price);
    }
}
