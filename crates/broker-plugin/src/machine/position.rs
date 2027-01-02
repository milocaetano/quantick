//! What is known of the net position.
//!
//! A complete snapshot sets it: orders and position are of one moment there.
//! Between two, the fills the plugin reports move it, so each round trip is
//! booked. A position line alone only shows that they disagree, and asks for a
//! snapshot: its fill may still be on its way.
//!
//! Without a `net`, or after a line that was refused, nobody knows it. The book
//! then holds none and the old one is kept aside, until a complete snapshot has
//! a `net` again.

use quantick_engine::Side;
use quantick_plugin_protocol::PositionReport;
use quantick_trading::{Fill, Position, TradeMode, VenueEvent, VenueNotice, signed_points};
use rust_decimal::Decimal;

use super::orders::Tracked;
use super::{PluginCore, is_recent};

const CLOSED_ELSEWHERE: &str = "no fill explains it; price estimated here";
pub const RESULT_UNREAD: &str = "a result could not be read; the day's loss may be higher";
const UNPRICED_FILL: &str = "its fill price was not reported, estimated here";

/// Fills that were said and not booked.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Unbooked {
    bought: Decimal,
    sold: Decimal,
}

impl Unbooked {
    pub(super) fn is_empty(&self) -> bool {
        self.bought.is_zero() && self.sold.is_zero()
    }

    pub(super) fn add(&mut self, side: Side, quantity: Decimal) {
        let of_side = match side {
            Side::Buy => &mut self.bought,
            Side::Sell => &mut self.sold,
        };
        *of_side = of_side.saturating_add(quantity);
    }
}

impl PluginCore {
    /// Another symbol or account: nothing is known of its position yet.
    pub(super) fn forget_position(&mut self, events: &mut Vec<VenueEvent>) {
        // No snapshot will show here what closed since the last one.
        let last = self.last_known.take();
        if last.is_some() {
            self.book.set_position(last);
        }
        let Unbooked { bought, sold } = self.unbooked;
        let mut held = sold.saturating_sub(bought);
        if self.baselined {
            held = self.booked();
            let change = self.said_net.unwrap_or(held).saturating_sub(held);
            self.unbooked.bought = bought.max(change);
            self.unbooked.sold = sold.max(-change);
        }
        self.settle_unbooked(held, events);
        self.said_net = None;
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
            self.lose_proof();
            self.last_known = self.book.take_position();
        }
    }

    /// An open position has to be stated again from here on. With none open, one may be
    /// opened unseen, and a list would not prove it closed.
    pub(super) fn lose_proof(&mut self) {
        self.proven &= self.book.position().is_some();
        self.lost = true;
    }

    /// A position line outside a snapshot.
    pub(super) fn on_position(&mut self, said: &PositionReport) {
        self.note_net(said);
        if Some(said.symbol.as_str()) != self.symbol() {
            return;
        }
        match said.net {
            None => self.refuse_position(),
            Some(net) => {
                let last = self.last_known.as_ref().filter(|_| self.unknown);
                let shown = last.map_or(self.booked(), net_of);
                self.said_net = (net != shown).then_some(net);
                if net != self.booked() {
                    self.disagree();
                    return;
                }
                // What fills opened on a position that was not proven is now stated.
                self.proven |= is_stated(said);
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

    /// The plugin said another position than the one shown, or it may lack a
    /// fill, so that is not current: entries wait, and the next complete
    /// snapshot is taken as it is.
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
        // One the plugin infers is no read of the broker's position.
        self.state_reads = (self.state_reads).saturating_add(u64::from(!said.inferred));
        let current = self.is_read() && !self.unknown;
        let stated = is_stated(said);
        if std::mem::take(&mut self.unknown) {
            let last = self.last_known.take();
            self.book.set_position(last);
        }
        let mut held = Decimal::ZERO;
        if !std::mem::replace(&mut self.baselined, true) {
            // What was open before the fills that came first.
            held = (net.saturating_sub(self.unbooked.bought)).saturating_add(self.unbooked.sold);
            self.start_from(net, said.avg_price);
            self.position_taken();
            self.estimated |= said.inferred && !net.is_zero();
            self.proven = stated;
            if !net.is_zero() || !self.working.is_empty() {
                events.push(self.adopted(net));
            }
        } else if net != self.booked() {
            if current {
                self.said_net = Some(net);
                return false;
            }
            // The broker may lag, so no result is counted from it.
            self.estimated |= said.inferred;
            self.move_unexplained(net, said.avg_price, CLOSED_ELSEWHERE, events);
            self.take_average(said);
            self.position_taken();
            self.estimated |= said.inferred && !net.is_zero();
            self.proven = false;
        } else {
            self.take_average(said);
            // What was proven before a loss is not after it, unless fills closed it.
            self.proven = stated || (self.proven && (net.is_zero() || !self.lost));
        }
        self.settle_unbooked(held, events);
        self.said_net = None;
        self.lost = false;
        self.inferred = said.inferred;
        true
    }

    /// The side a close has now, and the most it may take: never what a fill the book
    /// lacks may close, nor more than the plugin said last.
    pub(super) fn closable(&self) -> Option<(Side, Decimal)> {
        let open = self.book.position()?;
        let (gone, said) = match open.side {
            Side::Buy => (self.unbooked.sold, self.said_net),
            Side::Sell => (self.unbooked.bought, self.said_net.map(|net| -net)),
        };
        let gone_elsewhere = match open.side {
            Side::Buy => self.elsewhere.sold,
            Side::Sell => self.elsewhere.bought,
        };
        let left = (open.quantity.saturating_sub(gone)).saturating_sub(gone_elsewhere);
        let most = said.map_or(left, |said| said.min(left)).max(Decimal::ZERO);
        Some((open.side.opposite(), most))
    }

    /// The position settles what was filled and not booked, but for what may have
    /// opened and closed meanwhile, or closed `held` with nothing to show it. The
    /// result of that is said to be unknown: the day's loss counts nothing for it.
    fn settle_unbooked(&mut self, held: Decimal, events: &mut Vec<VenueEvent>) {
        self.elsewhere = Unbooked::default();
        let Unbooked { bought, sold } = std::mem::take(&mut self.unbooked);
        let bought = bought.saturating_add(held.max(Decimal::ZERO));
        let sold = sold.saturating_sub(held.min(Decimal::ZERO));
        let volume = bought.min(sold);
        if !volume.is_zero() {
            events.push(VenueEvent::Notice(VenueNotice::UnattributedClose {
                side: if held < Decimal::ZERO {
                    Side::Buy
                } else {
                    Side::Sell
                },
                volume,
                price: self.estimate(),
                reason: RESULT_UNREAD.to_owned(),
                pnl_points: None,
            }));
        }
    }

    /// The entry price of a position both sides agree on, if the plugin gave it. One
    /// that is only inferred takes nothing from a known price that it repeats, rounded.
    fn take_average(&mut self, said: &PositionReport) {
        if let (Some(average), Some(open)) = (said.avg_price, self.book.position_mut()) {
            let apart = open.avg_price.saturating_sub(average).abs();
            let same = apart < Decimal::new(1, average.scale());
            if said.inferred && !self.estimated && same {
                return;
            }
            open.avg_price = average;
            self.estimated = said.inferred;
        }
    }

    /// The net position the book holds, bought positive.
    pub(super) fn booked(&self) -> Decimal {
        self.book.position().map_or(Decimal::ZERO, net_of)
    }

    fn adopted(&self, net: Decimal) -> VenueEvent {
        let orders = self.working.len();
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

    /// Bring the book to `net` without a fill and a price to book it by: said,
    /// and never a round trip.
    fn move_unexplained(
        &mut self,
        net: Decimal,
        average: Option<Decimal>,
        why: &str,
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
                reason: why.to_owned(),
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

    /// One execution of the order `one` here. Without a price on both ends the
    /// round trip is reported and not booked. One while the position is not known
    /// or not read yet, or that it may include already, is left for the next
    /// snapshot: its result was counted with the position, or is when that shows
    /// the change, and never twice. So is any after it, for the book is behind then.
    pub(super) fn fill(
        &mut self,
        one: &Tracked,
        quantity: Decimal,
        price: Option<Decimal>,
        events: &mut Vec<VenueEvent>,
    ) {
        let side = one.side();
        let (role, exit) = one.fill_role();
        let fill = Fill {
            timestamp_ms: self.mark.as_ref().map_or(0, |mark| mark.timestamp_ms),
            agg_id: self.mark.as_ref().map_or(0, |mark| mark.agg_id),
            side,
            price: price.unwrap_or_else(|| self.estimate()),
            quantity,
            role,
        };
        events.push(VenueEvent::Filled(fill));
        if self.unknown || !self.baselined || one.maybe_counted || !self.unbooked.is_empty() {
            self.unbooked.add(side, quantity);
            if !self.unknown {
                self.disagree();
            }
            return;
        }
        let reduces = (self.book.position()).is_some_and(|open| open.side != side);
        if reduces && (price.is_none() || self.estimated) {
            let net = self.booked().saturating_add(signed(side, quantity));
            self.move_unexplained(net, price, UNPRICED_FILL, events);
            return;
        }
        if let Some(trade) = self.book.fill(&fill, exit, None) {
            let mode = self.account.as_ref().map(|facts| facts.trade_mode);
            events.push(VenueEvent::Closed {
                trade,
                broker_account: Some(mode.unwrap_or(TradeMode::Unknown)),
            });
        }
        self.estimated |= price.is_none();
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

/// Whether the broker itself says that this much is open.
fn is_stated(said: &PositionReport) -> bool {
    !said.inferred && said.net.is_some_and(|net| !net.is_zero())
}

fn net_of(open: &Position) -> Decimal {
    signed(open.side, open.quantity)
}

fn signed(side: Side, quantity: Decimal) -> Decimal {
    match side {
        Side::Buy => quantity,
        Side::Sell => -quantity,
    }
}
