//! The account's doors to the trading lock (`crate::trading_lock`).
//!
//! Every order that would open or grow exposure is judged before it is sent
//! — a market press, a resting or named placement, a reversal, an armed
//! strategy's entry and the reprice of a working entry — on whatever route
//! the account trades; every close is counted as it is journaled. An order
//! that only reduces the position, a close and a cancel never ask; what a
//! close on its way takes off is gone for that, so an opposite order beside one
//! that may open the other side asks as the entry it is, and so does one that
//! fills only while flat. What becomes of a reduction once the position it
//! reduces is gone is `reducing.rs`.
//!
//! A protective-leg edit asks only when it loosens, and then the stop rules
//! alone: no pause or day loss stands in the way of protection. A working
//! entry's stop is measured from the order's price
//! (`PaperAccount::lock_rebracket`), the open position's from its average
//! entry: set as one bracket from the card, a chart drag of its legs or an
//! armed strategy (`PaperAccount::lock_position_stop`), or a ladder's own stop
//! moved by its price (`PaperAccount::lock_moved_leg`). A tighter stop and a
//! target never ask.
//!
//! An entry over the size the lock allows goes at that size ([`Admit`]), the
//! contracts of its ladder without a stop left out first; a
//! working order's reprice cannot
//! change its size, so it is refused instead. The account tells the lock its
//! open result through its seat before every judgement and on every print
//! and poll (`auto_flatten.rs`). What it lets go is asked about at the locks the
//! host keeps beside it, if there are any (`order_locks.rs`).

use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, ClosedTrade, ExitPart, Order, OrderId, OrderRole, Position, TradeMode,
    VenueEvent,
};
use rust_decimal::Decimal;

use super::order_locks::{AskedEntry, Became, LooserStop};
use super::{AccountEnv, LockQuestion, PaperAccount, QuestionKind, RiskRefusal};
use crate::route::Route;
use crate::trading_lock::{
    Answer, Entry, LockHandle, LockMarks, LockMode, LockSeat, MarkBasis, MarkDisplay, Reason,
    RouteAsset,
};

/// Why an armed strategy's entry is refused while the trading lock stands.
pub const STRATEGY_ENTRY_LOCKED: &str = "the trading lock refuses new entries";

/// Why a strategy's new stop is refused: removed, or farther than the trading
/// lock's stop rules allow.
pub const STRATEGY_STOP_LOCKED: &str =
    "the trading lock refuses to remove this stop or move it there";

/// Why Reverse is off: it is sized on the position shown, which an order or a
/// close still on its way is about to change.
pub const REVERSE_WAITS: &str = "an order is still on its way - wait until it is answered, then press Reverse; Close and Flatten work now";

/// Why an entry never reached the venue: the risk per trade, the trading
/// lock, or a reverse pressed while something was on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryRefusal {
    Risk(RiskRefusal),
    Lock(Reason),
    ReverseWaits,
}

impl EntryRefusal {
    /// The refusal as the trader reads it.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Risk(refusal) => refusal.sentence(),
            Self::Lock(refusal) => refusal.sentence.clone(),
            Self::ReverseWaits => REVERSE_WAITS.to_owned(),
        }
    }
}

/// The lock's word on an order about to go: `Ok` with the quantity to send
/// and what to say, or the refusal.
pub(super) type LockGate = Result<Admit, Reason>;

/// An order the lock lets go: at `quantity`, the one asked unless trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Admit {
    pub quantity: Decimal,
    /// A trim to say, or a warn-mode breach.
    pub(super) note: Option<Reason>,
    /// The contracts trimmed off the order.
    pub(super) cut: Decimal,
    /// What a script lock would be asked, while the account records it.
    pub(super) question: Option<Box<LockQuestion>>,
    /// The number the locks beside the trading lock judged it by.
    pub(super) order: Option<u64>,
}

impl Admit {
    fn whole(quantity: Decimal) -> Self {
        Self {
            quantity,
            note: None,
            cut: Decimal::ZERO,
            question: None,
            order: None,
        }
    }

    /// `bracket` as the `side` order it was sent with goes: its parts are cut
    /// with the order's size.
    pub(super) fn protection(&self, side: Side, bracket: &Bracket) -> Bracket {
        bracket.cut(side, self.quantity + self.cut, self.cut)
    }

    /// This word on a reversal that is only the close it still is: a close
    /// asks nothing.
    pub(super) fn without_question(self) -> Self {
        Self {
            question: None,
            ..self
        }
    }
}

impl PaperAccount {
    /// Judge this account's entries by `lock` and count its closes there —
    /// the host's one lock, shared by every tab.
    /// Handing the same lock again keeps the account's seat at it.
    pub fn set_trading_lock(&mut self, lock: LockHandle) {
        if !(self.lock.as_ref()).is_some_and(|seat| seat.handle().same(&lock)) {
            self.lock = Some(lock.seat());
            let _ = self.told_lock();
        }
        self.follow_host_lock();
    }

    /// The asset this account trades, as market settings key it (`WIN`
    /// for every WIN contract): its day and rules at the lock are that
    /// asset's on its route. Told after the lock, whose seat keeps it.
    pub fn set_lock_asset(&mut self, asset: &str) {
        if let Some(seat) = &mut self.lock
            && seat.asset() != asset
        {
            seat.set_asset(asset);
            let _ = self.told_lock();
        }
    }

    /// Where this account stands at the lock: its route and asset.
    #[must_use]
    pub fn lock_at(&self) -> RouteAsset<'_> {
        RouteAsset {
            route: self.route_kind(),
            asset: self.lock.as_ref().map_or("", LockSeat::asset),
        }
    }

    /// Whether this account's orders are refused or only warned, by the
    /// trading lock's rules and by its risk per trade alike: the lock's mode
    /// for its asset, refuse until the host hands a lock.
    #[must_use]
    pub fn lock_mode(&self) -> LockMode {
        self.trading_lock()
            .map_or_else(LockMode::default, |lock| lock.mode(self.lock_at().asset))
    }

    /// The lock this account answers to on its route, once the host handed
    /// one: a recording's own while one plays (`replay_lock.rs`).
    #[must_use]
    pub fn trading_lock(&self) -> Option<&LockHandle> {
        self.lock_on(self.route_kind())
    }

    /// The open position's result at the last price, in points times
    /// contracts; `None` while flat or unpriced.
    /// `0` while a position is held unpriced, or while the broker shown
    /// cannot say (no link, reconnecting, not read): `None` only while known
    /// flat.
    pub(super) fn open_points(&self) -> Option<Decimal> {
        let venue = self.venue();
        match venue.position().filter(|_| !self.last_read()) {
            Some(position) => {
                Some((venue.mark_price()).map_or(Decimal::ZERO, |mark| position.open_points(mark)))
            }
            None => (self.cannot_write() || venue.position_unknown()).then_some(Decimal::ZERO),
        }
    }

    /// Tell the lock this account's open result on its route now, and hand
    /// back the lock to judge by.
    pub(super) fn told_lock(&self) -> Option<&LockHandle> {
        let (at, host) = (self.lock_at(), self.lock.as_ref()?);
        let seat = self.seat_on(at.route)?;
        if !seat.handle().same(host.handle()) {
            // What a recording's simulator holds is no part of the live day.
            host.tell_open(at, None);
        }
        seat.tell_open(at, self.open_points());
        Some(seat.handle())
    }

    /// What the lock's day rules hold against any entry on this account's
    /// route now, before an order is in view: what the entry buttons show.
    #[must_use]
    pub fn lock_standing(&self) -> Answer {
        (self.told_lock()).map_or(Answer::Pass, |lock| lock.judge(self.lock_at(), None))
    }

    /// Where the lock's price-axis marks stand on this account's route
    /// (`crate::trading_lock::mark`): from the open position, else from an
    /// entry of `ticket_quantity` at the last price. `None` without a lock,
    /// with the daily-loss rule off, flat with no price or quantity yet, or
    /// while the broker's position is not read, or only as it was read last.
    #[must_use]
    pub fn lock_marks(&self, ticket_quantity: Option<Decimal>) -> Option<LockMarks> {
        let lock = self.trading_lock().filter(|_| !self.last_read())?;
        let basis = match self.venue().position() {
            Some(open) => MarkBasis::Position {
                long: open.side == Side::Buy,
                entry: open.avg_price,
                quantity: open.quantity,
            },
            None if self.venue().position_unknown() => return None,
            None => MarkBasis::Flat {
                price: self.mark_price()?,
                quantity: ticket_quantity?,
            },
        };
        lock.marks(self.lock_at(), &basis, self.tick())
    }

    /// How the trader wants the marks drawn.
    #[must_use]
    pub fn lock_mark(&self) -> MarkDisplay {
        self.lock_mark
    }

    /// Draw the marks as `display` asks.
    pub fn set_lock_mark(&mut self, display: MarkDisplay) {
        self.lock_mark = display;
    }

    /// Whether an order of `quantity` on `side` would open or grow exposure:
    /// anything but the other side of the open position, at no more than
    /// what is left of it once every close on its way and every order on that
    /// side already working or in flight — `except` the one being judged — has
    /// filled. The position's own stops and targets are not ahead of it: they
    /// close, never open, and moving one never grows. One that is `flat_only`
    /// never reduces: it waits for the position to go, and then opens. An
    /// unknown size is treated as growing.
    #[must_use]
    pub fn grows_exposure(
        &self,
        side: Side,
        quantity: Option<Decimal>,
        except: Option<OrderId>,
        flat_only: bool,
    ) -> bool {
        let (Some(open), Some(quantity)) = (self.venue().position(), quantity) else {
            return true;
        };
        if flat_only {
            return true;
        }
        let mut legs = (self.venue().working_orders().iter()).filter(|order| order.is_protective());
        !legs.any(|leg| Some(leg.id) == except)
            && (open.side == side || quantity + self.pending(side, except) > self.kept(open))
    }

    /// What of `open` no close on its way takes off.
    fn kept(&self, open: &Position) -> Decimal {
        open.quantity.saturating_sub(self.venue().closing())
    }

    /// The lock's word on an order of `quantity` on `side` at `reference`,
    /// protected by `bracket`. One that only reduces always goes; `flat_only`,
    /// it never reduces.
    pub(super) fn lock_entry(
        &self,
        side: Side,
        quantity: Decimal,
        reference: Decimal,
        bracket: &Bracket,
        flat_only: bool,
    ) -> LockGate {
        let admit = self.judge_new(side, quantity, reference, bracket, flat_only)?;
        let asked = AskedEntry {
            kind: QuestionKind::Entry,
            side,
            reference,
            bracket,
            except: None,
            flat_only,
        };
        let mut admit = self.beside_entry(admit, asked)?;
        let sizes = (quantity, admit.quantity);
        let bracket = &admit.protection(side, bracket);
        let kind = QuestionKind::Entry;
        admit.question = self.lock_question(kind, side, sizes, reference, bracket, flat_only);
        Ok(admit)
    }

    /// [`Self::lock_entry`] for an order only looked at: no question is built.
    fn judge_new(
        &self,
        side: Side,
        quantity: Decimal,
        reference: Decimal,
        bracket: &Bracket,
        flat_only: bool,
    ) -> LockGate {
        self.judge_entry(
            side,
            quantity,
            None,
            stop_points(bracket, Away::Around(reference)),
            flat_only,
        )
    }

    /// The size and bracket an entry at `price` goes out with, as
    /// [`Self::place_resting`] works them out: the risk per trade or the typed
    /// size, then the lock's trim. `None` where one of them refuses it.
    #[must_use]
    pub fn entry_as_sent(
        &self,
        side: Side,
        price: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> Option<(Decimal, Bracket)> {
        let (state, resting) = self.risk_sized(side, price, ticket, env);
        if state.blocks_entry(self.lock_mode()) {
            return None;
        }
        let (quantity, bracket) = match state.derived_quantity() {
            Some(quantity) => (quantity, resting),
            None => {
                let quantity = env.form.quantity.clone().ok()?;
                let bracket = self.aim_bracket(side, price, quantity, ticket, env);
                (quantity, bracket)
            }
        };
        let admit = (self.judge_new(side, quantity, price, &bracket, false)).ok()?;
        Some((admit.quantity, admit.protection(side, &bracket)))
    }

    /// The lock's word on moving working order `id` to `price`: judged as
    /// the entry it becomes there, its stop measured from the new price,
    /// when it would grow exposure. A working order keeps its size, so one
    /// the lock would trim is refused. A ladder's own leg is no entry
    /// ([`Self::lock_moved_leg`]).
    pub(super) fn lock_reprice(&self, id: OrderId, price: Decimal) -> LockGate {
        let orders = self.venue().working_orders();
        let Some(order) = orders.iter().find(|order| order.id == id) else {
            // Gone already: nothing to judge, and a reprice sends no quantity.
            return Ok(Admit::whole(Decimal::ZERO));
        };
        if order.is_protective() {
            return self.lock_moved_leg(order, price);
        }
        let stop = stop_points(&order.bracket, Away::Around(price));
        let admit =
            self.judge_entry(order.side, order.quantity, Some(id), stop, order.flat_only)?;
        let kind = QuestionKind::Reprice(id);
        let asked = AskedEntry {
            kind,
            side: order.side,
            reference: price,
            bracket: &order.bracket,
            except: Some(id),
            flat_only: order.flat_only,
        };
        let admit = self.beside_entry(self.untrimmed(admit)?, asked)?;
        let mut admit = self.untrimmed(admit)?;
        let sizes = (order.quantity, admit.quantity);
        admit.question = self.lock_question(
            kind,
            order.side,
            sizes,
            price,
            &order.bracket,
            order.flat_only,
        );
        Ok(admit)
    }

    /// The lock's word on moving a ladder's own `leg` to `price`: a stop moved
    /// farther on the position's loss side is judged as the position's whole
    /// stop is, at its own new distance. A tighter stop and a target never ask.
    fn lock_moved_leg(&self, leg: &Order, price: Decimal) -> LockGate {
        let position = self.venue().position();
        let Some(open) = position.filter(|_| leg.role == OrderRole::StopLoss) else {
            return Ok(Admit::whole(leg.quantity));
        };
        let away = Away::Losing(open.side, open.avg_price);
        if (leg.price).is_none_or(|from| away.of(price) <= away.of(from)) {
            return Ok(Admit::whole(leg.quantity));
        }
        let part = ExitPart {
            quantity: Some(leg.quantity),
            stop_loss: Some(price),
            take_profit: None,
        };
        // A whole stop beside the ladder closes all of it no farther than there.
        let whole = open.stop_loss.map(|stop| away.of(stop));
        let points = whole.map_or(away.of(price), |whole| whole.min(away.of(price)));
        let kind = QuestionKind::StopLoosened(BracketTarget::Order(leg.id));
        let bracket = Bracket::ladder(&[part]);
        let shown = bracket.as_ref().copied().unwrap_or_default();
        let mut admit = self.judge_held_stop(open, Some(points), kind, leg.quantity, &shown)?;
        admit.question = bracket.ok().and_then(|bracket| {
            let sizes = (leg.quantity, leg.quantity);
            self.lock_question(kind, open.side, sizes, open.avg_price, &bracket, false)
        });
        Ok(admit)
    }

    /// The stop rules' word on a stop `stop_points` away from the average
    /// entry of `open`, at its whole size; then the locks' beside it, asked about
    /// the `quantity` contracts `bracket` covers.
    fn judge_held_stop(
        &self,
        open: &Position,
        stop_points: Option<Decimal>,
        kind: QuestionKind,
        quantity: Decimal,
        bracket: &Bracket,
    ) -> LockGate {
        let Some(lock) = self.told_lock() else {
            return Ok(Admit::whole(open.quantity));
        };
        let entry = Entry {
            quantity: open.quantity,
            reducing: Decimal::ZERO,
            held: Decimal::ZERO,
            exposure: open.quantity,
            stop_points,
        };
        let own = self.open_points().unwrap_or_default();
        let admit = gate(
            open.quantity,
            lock.judge_stop(self.lock_at(), &entry, stop_points, own),
        )?;
        let stop = LooserStop {
            kind,
            side: open.side,
            quantity,
            reference: open.avg_price,
            bracket,
            entry,
            farthest: stop_points,
            own,
        };
        self.beside_stop(admit, stop)
    }

    /// The lock's word on giving working order `id` `bracket`: when it
    /// grows exposure and the edit loosens its stop ([`loosens`]), the new
    /// stop judged by the stop rules alone at the order's size. So is an edit
    /// that has its fill replace a stop beside it by a farther one
    /// ([`Self::stop_beside`]). A tighter stop, a stop where there was none to
    /// replace, and a target never ask.
    pub(super) fn lock_rebracket(&self, id: OrderId, bracket: &Bracket) -> LockGate {
        let orders = self.venue().working_orders();
        let Some(order) = orders.iter().find(|order| order.id == id) else {
            // Gone already: the venue answers for an unknown order.
            return Ok(Admit::whole(Decimal::ZERO));
        };
        let reference = (order.price)
            .or_else(|| self.mark_price())
            .unwrap_or_default();
        let beside = (!order.flat_only && bracket.parts().any(|part| part.stop_loss.is_some()))
            .then(|| self.stop_beside(order, reference, bracket))
            .flatten()
            .map(|stop| Bracket::whole(Some(stop), None));
        let losing = Away::Losing(order.side, reference);
        let (from, away) = beside
            .filter(|beside| loosens(beside, bracket, losing, order.quantity))
            .map_or((order.bracket, Away::Around(reference)), |beside| {
                (beside, losing)
            });
        if !loosens(&from, bracket, away, order.quantity) {
            return Ok(Admit::whole(order.quantity));
        }
        let kept = !strips(&from, bracket, order.quantity);
        let farthest = reach(bracket, away).filter(|_| kept);
        let stop = stop_points(bracket, Away::Around(reference));
        let entry = self.growing_entry(order.side, order.quantity, Some(id), stop, order.flat_only);
        let kind = QuestionKind::StopLoosened(BracketTarget::Order(id));
        // An add's part without a stop reads as if it took nothing away.
        let why = |mut reason: Reason| {
            if beside == Some(from) && !kept {
                reason.sentence = format!(
                    "filled, these exits replace the stops already there and one part has none - {}",
                    reason.sentence
                );
            }
            reason
        };
        let mut admit = match entry {
            Some((lock, entry)) => {
                let answer = lock.judge_stop(self.lock_at(), &entry, farthest, Decimal::ZERO);
                let stop = LooserStop {
                    kind,
                    side: order.side,
                    quantity: order.quantity,
                    reference,
                    bracket,
                    entry,
                    farthest,
                    own: Decimal::ZERO,
                };
                let mut admit = gate(order.quantity, answer).map_err(why)?;
                admit.note = admit.note.map(why);
                self.beside_stop(admit, stop)?
            }
            None => Admit::whole(order.quantity),
        };
        admit.question = self.lock_question(
            kind,
            order.side,
            (order.quantity, admit.quantity),
            reference,
            bracket,
            order.flat_only,
        );
        Ok(admit)
    }

    /// The stop beside `order` that its fill would leave in place as it is, and
    /// replace under `bracket`: the open position's, or else the nearest to
    /// `reference` of the other entries that may fill before it. A whole stop
    /// replaces a whole one and a ladder a ladder; a whole one stays beside a
    /// ladder and covers everything.
    fn stop_beside(&self, order: &Order, reference: Decimal, bracket: &Bracket) -> Option<Decimal> {
        let whole = !bracket.is_laddered() && order.bracket.stop_loss().is_none();
        let ladder = order.bracket.parts().all(|part| part.stop_loss.is_none());
        let held = (self.venue().position()).filter(|open| open.side == order.side);
        if let Some(stop) = held.and_then(|open| open.stop_loss) {
            return whole.then_some(stop);
        }
        let entries = self.entries(order.side, Some(order.id));
        // One that fills only while flat never joins an open position.
        let joins = |other: &&&Order| {
            (held.is_none() || !other.flat_only)
                && if other.bracket.is_laddered() {
                    ladder
                } else {
                    whole
                }
        };
        let parts = (entries.iter().filter(joins)).flat_map(|other| other.bracket.parts());
        let nearest = (parts.filter_map(|part| part.stop_loss))
            .min_by_key(|stop| Away::Losing(order.side, reference).of(*stop));
        held.filter(|_| ladder)
            .and_then(|open| self.held_stop(open))
            .or(nearest)
    }

    /// The stop that guards `open`: a whole one the position holds covers every
    /// rung; without one, the farthest rung is, however many there are.
    fn held_stop(&self, open: &Position) -> Option<Decimal> {
        let away = Away::Losing(open.side, open.avg_price);
        let legs = self.venue().working_orders().iter();
        let stops = legs.filter(|leg| leg.role == OrderRole::StopLoss);
        let farthest = (stops.filter_map(|leg| leg.price)).max_by_key(|stop| away.of(*stop));
        open.stop_loss.or(farthest)
    }

    /// The lock's word on giving the open position the stop of `bracket`:
    /// when it loosens what guards it now (a ladder's legs included), the
    /// new stop judged by the stop rules alone at the position's whole size,
    /// as the entry it was. Both are measured on the loss side of the
    /// average entry, so a stop trailed past it risks nothing and one
    /// flipped back to the loss side asks. A tighter stop and a stop where
    /// there was none never ask; flat, nothing does.
    pub(super) fn lock_position_stop(&self, bracket: &Bracket) -> LockGate {
        let Some(open) = self.venue().position() else {
            return Ok(Admit::whole(Decimal::ZERO));
        };
        let away = Away::Losing(open.side, open.avg_price);
        let from = Bracket::whole(self.held_stop(open), None);
        let to = Bracket::whole(bracket.stop_loss(), None);
        if !loosens(&from, &to, away, open.quantity) {
            return Ok(Admit::whole(open.quantity));
        }
        let kind = QuestionKind::StopLoosened(BracketTarget::Position);
        let points = stop_points(&to, away);
        let mut admit = self.judge_held_stop(open, points, kind, open.quantity, bracket)?;
        admit.question = self.lock_question(
            kind,
            open.side,
            (open.quantity, open.quantity),
            open.avg_price,
            bracket,
            false,
        );
        Ok(admit)
    }

    pub(super) fn judge_entry(
        &self,
        side: Side,
        quantity: Decimal,
        except: Option<OrderId>,
        stop_points: Option<Decimal>,
        flat_only: bool,
    ) -> LockGate {
        let growing = self.growing_entry(side, quantity, except, stop_points, flat_only);
        let Some((lock, entry)) = growing else {
            return Ok(Admit::whole(quantity));
        };
        gate(quantity, lock.judge(self.lock_at(), Some(&entry)))
    }

    /// The lock to ask and what an order of `quantity` on `side` would do,
    /// as it measures it; `None` without a lock, or when the order would not
    /// open or grow exposure. One that is `flat_only` fills once the position on
    /// the other side is gone, and opens all of it.
    pub(super) fn growing_entry(
        &self,
        side: Side,
        quantity: Decimal,
        except: Option<OrderId>,
        stop_points: Option<Decimal>,
        flat_only: bool,
    ) -> Option<(&LockHandle, Entry)> {
        let lock = self.told_lock()?;
        let open = self.venue().position();
        if let Some(open) = open.filter(|open| flat_only && open.side != side) {
            // The others on this side close what is open first.
            let beside = (self.pending(side, except) - open.quantity).max(Decimal::ZERO);
            let entry = Entry {
                quantity,
                reducing: Decimal::ZERO,
                held: Decimal::ZERO,
                exposure: quantity + beside,
                stop_points,
            };
            return Some((lock, entry));
        }
        if !self.grows_exposure(side, Some(quantity), except, flat_only) {
            return None;
        }
        let held = open
            .filter(|open| open.side == side)
            .map_or(Decimal::ZERO, |open| open.quantity);
        let reducing = open
            .filter(|open| open.side != side)
            .map_or(Decimal::ZERO, |open| {
                (self.kept(open) - self.pending(side, except)).clamp(Decimal::ZERO, quantity)
            });
        let entry = Entry {
            quantity,
            reducing,
            held,
            exposure: self.exposure_after(side, quantity, except),
            stop_points,
        };
        Some((lock, entry))
    }

    /// Count a journaled close on the route it closed on.
    pub(super) fn count_close(&self, trade: &ClosedTrade, broker_account: Option<TradeMode>) {
        let route = broker_account.map_or(Route::Sim, crate::route::of_mode);
        if let Some(lock) = self.lock_on(route) {
            let asset = self.lock_at().asset;
            lock.record_close(RouteAsset { route, asset }, trade);
        }
    }

    /// Post the lock's refusal as the toast, in the route's word.
    pub(super) fn say_lock_refusal(&mut self, refusal: &Reason) {
        let word = self.route_kind().word();
        self.set_toast(format!("{word}: {}", refusal.sentence));
    }

    /// Post a trim or a warn-mode breach after the order went, over its fill
    /// toast: the one slot shows the newest, and the lock's word is the news.
    /// The order's question, if it raised one, is queued here too, and the locks
    /// beside hear what became of it: `events`.
    pub(super) fn say_lock_note(&mut self, admit: &Admit, events: &[VenueEvent]) {
        let quantity = admit.quantity;
        self.order_became(admit, Became::Sent { quantity, events });
        if let Some(question) = &admit.question {
            self.queue_lock_question(question);
        }
        if let Some(note) = &admit.note {
            let word = self.route_kind().word();
            let trimmed = !admit.cut.is_zero();
            let lead = if trimmed { "" } else { "lock warning - " };
            self.set_toast(format!("{word}: {lead}{}", note.sentence));
        }
    }

    /// [`Self::say_lock_note`] after a stop edit: when the venue rejected it, the
    /// stop is still there, and its reason is what the trader reads.
    pub(super) fn say_edit_note(&mut self, admit: &Admit, events: &[VenueEvent]) {
        let rejected = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        let mut admit = admit.clone();
        admit.note = admit.note.filter(|_| !events.iter().any(rejected));
        self.say_lock_note(&admit, events);
    }

    /// The position on `side` once an order of `quantity` there fills, with
    /// every other entry on that side working or in flight — `except` the
    /// one being judged — filled before it, and every close on its way when it
    /// is the other side.
    fn exposure_after(&self, side: Side, quantity: Decimal, except: Option<OrderId>) -> Decimal {
        let filled = quantity + self.pending(side, except);
        match self.venue().position() {
            Some(open) if open.side == side => open.quantity + filled,
            Some(open) => (filled - self.kept(open)).max(Decimal::ZERO),
            None => filled,
        }
    }

    /// The quantity of every entry on `side` working or in flight, but
    /// `except`.
    pub(super) fn pending(&self, side: Side, except: Option<OrderId>) -> Decimal {
        (self.entries(side, except).iter())
            .map(|order| order.quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add)
    }

    /// Every entry on `side` working or in flight, but `except`.
    fn entries(&self, side: Side, except: Option<OrderId>) -> Vec<&Order> {
        let venue = self.venue();
        let mut in_flight = Vec::new();
        venue.in_flight_entries(&mut in_flight);
        let in_flight = in_flight
            .into_iter()
            .filter_map(|id| venue.in_flight_entry(id));
        (venue.working_orders().iter().chain(in_flight))
            .filter(|order| !order.is_protective())
            .filter(|order| order.side == side && Some(order.id) != except)
            .collect()
    }
}

fn gate(quantity: Decimal, verdict: Answer) -> LockGate {
    match verdict {
        Answer::Pass => Ok(Admit::whole(quantity)),
        Answer::Trim { to, note } => Ok(Admit {
            note: Some(note),
            cut: quantity - to,
            ..Admit::whole(to)
        }),
        Answer::Warn(warning) => Ok(Admit {
            note: Some(warning),
            ..Admit::whole(quantity)
        }),
        Answer::Refuse(refusal) => Err(refusal),
    }
}

/// Where a stop's distance is measured from.
#[derive(Clone, Copy)]
pub(super) enum Away {
    /// Either side of a working entry's price: its stop can only rest on
    /// the side it loses on.
    Around(Decimal),
    /// The loss side of an open position's average entry, for its side: a
    /// stop trailed past the entry risks nothing.
    Losing(Side, Decimal),
}

impl Away {
    /// How many points `stop` risks per contract.
    fn of(self, stop: Decimal) -> Decimal {
        match self {
            Self::Around(reference) => reference.saturating_sub(stop).abs(),
            Self::Losing(Side::Buy, entry) => entry.saturating_sub(stop).max(Decimal::ZERO),
            Self::Losing(Side::Sell, entry) => stop.saturating_sub(entry).max(Decimal::ZERO),
        }
    }
}

/// Whether `to` protects less of `quantity` than `from`, measured `away`:
/// every stop gone, more contracts without one, or the farthest moved farther.
fn loosens(from: &Bracket, to: &Bracket, away: Away, quantity: Decimal) -> bool {
    match (reach(from, away), reach(to, away)) {
        (Some(_), None) => true,
        (Some(was), Some(now)) => now > was || strips(from, to, quantity),
        (None, _) => false,
    }
}

/// The farthest stop, measured `away`, among the parts that carry one.
fn reach(bracket: &Bracket, away: Away) -> Option<Decimal> {
    let stops = bracket.parts().filter_map(|part| part.stop_loss);
    stops.map(|stop| away.of(stop)).max()
}

/// Whether `to` leaves without a stop a part, or contracts of `quantity`, that
/// `from` covers.
fn strips(from: &Bracket, to: &Bracket, quantity: Decimal) -> bool {
    let covers = |bracket: &Bracket| bracket.parts().all(|part| part.stop_loss.is_some());
    (covers(from) && !covers(to)) || bare(to, quantity) > bare(from, quantity)
}

/// How many of `quantity` contracts `bracket` leaves without a stop.
fn bare(bracket: &Bracket, quantity: Decimal) -> Decimal {
    let parts = bracket.fitted_parts(quantity).into_iter();
    let stopped = parts.filter(|part| part.stop_loss.is_some());
    let covered = stopped.filter_map(|part| part.quantity).sum::<Decimal>();
    (quantity - covered).max(Decimal::ZERO)
}

/// How far the entry's farthest stop sits, measured `away`, per contract;
/// `None` when any part of the exit carries no stop.
pub(super) fn stop_points(bracket: &Bracket, away: Away) -> Option<Decimal> {
    let mut farthest: Option<Decimal> = None;
    for part in bracket.parts() {
        let distance = away.of(part.stop_loss?);
        farthest = Some(farthest.map_or(distance, |far| far.max(distance)));
    }
    farthest
}
