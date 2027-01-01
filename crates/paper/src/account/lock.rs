//! The account's doors to the trading lock (`crate::trading_lock`).
//!
//! Every order that would open or grow exposure is judged before it is sent
//! — a market press, a resting or named placement, a reversal, an armed
//! strategy's entry and the reprice of a working entry — on whatever route
//! the account trades; every close is counted as it is journaled. An order
//! that only reduces the position, a close and a cancel never ask; what a
//! close or a market order on its way takes off is gone for that, so an opposite
//! order beside one that may open the other side asks as the entry it is, and so
//! does one that fills only while flat. Exits resting on its side do not count
//! for that. What becomes of a reduction once the position it reduces is gone is
//! `reducing.rs`.
//!
//! A protective-leg edit asks only when it loosens, and then the stop rules
//! alone: no pause or day loss stands in the way of protection. It loosens when
//! the contracts it covers risk more together, or one of them loses its stop. A
//! stop of the position moved away within a profit risks nothing more: only the
//! locks beside are asked. A working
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
    Bracket, BracketTarget, ClosedTrade, EntryKind, ExitPart, Order, OrderId, OrderRole, Position,
    TradeMode, VenueEvent,
};
use rust_decimal::Decimal;

use super::order_locks::{AskedEntry, Became, LooserStop, SCRIPT_LOCK, untold};
use super::{AccountEnv, LockQuestion, PaperAccount, QuestionKind, RiskRefusal};
use crate::kept_day::CloseMoney;
use crate::plugin_api::notices::{Level, Message, YesNo};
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

/// The most words of lock scripts kept for the strip; the oldest goes first.
pub(super) const MAX_LOCK_WORDS: usize = 8;

/// Why an entry never reached the venue: the risk per trade, the trading
/// lock, or a reverse pressed while something was on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryRefusal {
    Risk(RiskRefusal),
    Lock(Reason),
    ReverseWaits,
    /// The selected exit plan cannot be used; the sentence says why.
    Plan(String),
}

impl EntryRefusal {
    /// The refusal as the trader reads it.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Risk(refusal) => refusal.sentence(),
            Self::Lock(refusal) => refusal.sentence.clone(),
            Self::ReverseWaits => REVERSE_WAITS.to_owned(),
            Self::Plan(sentence) => sentence.clone(),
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
    /// `note` holds a warning, and not only a trim.
    pub(super) warns: bool,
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
            warns: false,
            cut: Decimal::ZERO,
            question: None,
            order: None,
        }
    }

    /// `bracket` as the `side` order it was sent with goes: its parts are cut
    /// with the order's size, and one beyond it stays out where the locks beside
    /// were asked.
    pub(super) fn protection(&self, side: Side, bracket: &Bracket) -> Bracket {
        let whole = self.quantity + self.cut;
        let told = self.order.map(|_| bracket.within(whole));
        told.as_ref().unwrap_or(bracket).cut(side, whole, self.cut)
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

    /// Whether the lock can still close this account's position by itself
    /// ([`crate::trading_lock::TradingLock::closes`]).
    pub(crate) fn lock_closes(&self) -> bool {
        (self.trading_lock()).is_some_and(|lock| lock.closes(self.lock_at()))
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
    /// unknown size is treated as growing. The lock's own measure is
    /// [`Self::asks`].
    #[must_use]
    pub fn grows_exposure(
        &self,
        side: Side,
        quantity: Option<Decimal>,
        except: Option<OrderId>,
        flat_only: bool,
    ) -> bool {
        self.outgrows(side, quantity, except, flat_only, Self::pending)
    }

    /// Whether the lock is asked about an order of `quantity` on `side`:
    /// [`Self::grows_exposure`], but an exit resting on that side is one more
    /// way out and not ahead of it. Whichever is left without a position is
    /// judged then (`reducing.rs`).
    fn asks(
        &self,
        side: Side,
        quantity: Decimal,
        except: Option<OrderId>,
        flat_only: bool,
    ) -> bool {
        self.outgrows(side, Some(quantity), except, flat_only, Self::leaving)
    }

    /// Whether a market order of `quantity` on `side` would only take off what
    /// is open, so no lock is asked about it.
    pub(crate) fn only_reduces(&self, side: Side, quantity: Decimal) -> bool {
        !self.asks(side, quantity, None, false)
    }

    fn outgrows(
        &self,
        side: Side,
        quantity: Option<Decimal>,
        except: Option<OrderId>,
        flat_only: bool,
        ahead: fn(&Self, Side, Option<OrderId>) -> Decimal,
    ) -> bool {
        let (Some(open), Some(quantity)) = (self.venue().position(), quantity) else {
            return true;
        };
        if flat_only {
            return true;
        }
        let mut legs = (self.venue().working_orders().iter()).filter(|order| order.is_protective());
        !legs.any(|leg| Some(leg.id) == except)
            && (open.side == side
                || quantity.saturating_add(ahead(self, side, except)) > self.kept(open))
    }

    /// What of `open` no close on its way takes off.
    pub(super) fn kept(&self, open: &Position) -> Decimal {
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

    /// The lock's word on `quantity`, where it lets no more than `held` go:
    /// a close, which needs no question.
    pub(super) fn lock_closing_only(
        &self,
        side: Side,
        quantity: Decimal,
        held: Decimal,
        reference: Decimal,
        bracket: &Bracket,
    ) -> Option<Admit> {
        let admit = self
            .judge_new(side, quantity, reference, bracket, false)
            .ok()?;
        let asked = AskedEntry {
            kind: QuestionKind::Entry,
            side,
            reference,
            bracket,
            except: None,
            flat_only: false,
        };
        let admit = self.beside_entry(admit, asked).ok()?;
        (admit.quantity <= held).then_some(admit)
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
        self.judge_entry(side, quantity, None, (bracket, reference), flat_only)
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
        let size = (state.derived_quantity()).or_else(|| env.form.quantity.as_ref().ok().copied());
        // What is shown here rests, so reducing does not excuse its plan.
        let unusable = self.exit_refusal(side, price, size, true, env).is_some();
        if unusable || state.blocks_entry(self.lock_mode()) {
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
        self.judge_working(order, price, " - cancel it and place the size allowed")
    }

    /// The lock's word on working `order` at `price`, as the entry it is there.
    /// It goes whole or not at all: `instead` is what a trimmed one is told to do.
    pub(super) fn judge_working(&self, order: &Order, price: Decimal, instead: &str) -> LockGate {
        let id = order.id;
        let exits = (&order.bracket, price);
        let admit =
            self.judge_entry(order.side, order.quantity, Some(id), exits, order.flat_only)?;
        let kind = QuestionKind::Reprice(id);
        let asked = AskedEntry {
            kind,
            side: order.side,
            reference: price,
            bracket: &order.bracket,
            except: Some(id),
            flat_only: order.flat_only,
        };
        let admit = self.beside_entry(self.untrimmed(admit, instead)?, asked)?;
        let mut admit = self.untrimmed(admit, instead)?;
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
    /// stop is, at its own new distance or, where that is more, at what the
    /// position then risks a contract. One moved away within a profit asks the
    /// locks beside alone. A tighter stop and a target never ask.
    fn lock_moved_leg(&self, leg: &Order, price: Decimal) -> LockGate {
        let position = self.venue().position();
        let Some(open) = position.filter(|_| leg.role == OrderRole::StopLoss) else {
            return Ok(Admit::whole(leg.quantity));
        };
        let away = Away::Losing(open.side, open.avg_price);
        let from = (leg.price).filter(|from| depth(open.side, price) > depth(open.side, *from));
        let Some(from) = from else {
            return Ok(Admit::whole(leg.quantity));
        };
        let part = ExitPart {
            quantity: Some(leg.quantity),
            stop_loss: Some(price),
            take_profit: None,
        };
        // A whole stop beside the ladder closes all of it no farther than there.
        let whole = open.stop_loss.map(|stop| away.of(stop));
        let points = whole.map_or(away.of(price), |whole| whole.min(away.of(price)));
        let guards = self.guards(open, Some((leg.id, price)));
        let bare = open.quantity - covered(&guards);
        let all = risk(&guards, away).saturating_add(bare.saturating_mul(points));
        // Rounded down, so that a loss exactly at the limit goes.
        let each = (all.checked_div(open.quantity))
            .map_or(points, |each| each.trunc_with_scale(RISK_DECIMALS));
        let kind = QuestionKind::StopLoosened(BracketTarget::Order(leg.id));
        let bracket = Bracket::ladder(&[part]);
        let shown = bracket.as_ref().copied().unwrap_or_default();
        let stop = LooserStop {
            kind,
            side: open.side,
            quantity: leg.quantity,
            reference: open.avg_price,
            bracket: &shown,
            entry: held_entry(open, Some(points)),
            farthest: Some(points.max(each)),
            own: self.open_points().unwrap_or_default(),
            flat_only: false,
        };
        let mut admit = self.judge_held_stop(stop, away.of(price) > away.of(from))?;
        admit.question = bracket.ok().and_then(|bracket| {
            let sizes = (leg.quantity, leg.quantity);
            self.lock_question(kind, open.side, sizes, open.avg_price, &bracket, false)
        });
        Ok(admit)
    }

    /// The stop rules' word on `stop` of the open position, at its whole size,
    /// where it `loosens` what guards it; then the locks' beside it.
    fn judge_held_stop(&self, stop: LooserStop<'_>, loosens: bool) -> LockGate {
        let quantity = stop.entry.quantity;
        let Some(lock) = self.told_lock() else {
            return Ok(Admit::whole(quantity));
        };
        let admit = if loosens {
            let answer = lock.judge_stop(self.lock_at(), &stop.entry, stop.farthest, stop.own);
            gate(quantity, answer)?
        } else {
            Admit::whole(quantity)
        };
        self.beside_stop(admit, stop)
    }

    /// [`Self::lock_rebracket`], and where it refuses or warns of an order that adds to nothing
    /// new parts that cover nothing of it, its word on `bracket` without them,
    /// which is then what goes: left in, they would cover what an order placed
    /// later opens first.
    pub(super) fn lock_order_bracket(&self, id: OrderId, bracket: &mut Bracket) -> LockGate {
        let word = self.lock_rebracket(id, bracket);
        let rule = match &word {
            Err(refusal) if refusal.rule != SCRIPT_LOCK => refusal.rule,
            Ok(Admit {
                warns: true,
                note: Some(note),
                ..
            }) => note.rule,
            _ => return word,
        };
        let mut orders = self.venue().working_orders().iter();
        let Some(order) = orders.find(|order| order.id == id) else {
            return word;
        };
        let held = (self.venue().position()).is_some_and(|open| open.side == order.side);
        let joins = held || !self.pending(order.side, Some(id)).is_zero();
        let within = bracket.within(order.quantity);
        if within == *bracket || joins || order.bracket.outsizes(order.quantity) {
            return word;
        }
        let mut admit = self.lock_rebracket(id, &within)?;
        if word.is_ok() && admit.warns {
            return word;
        }
        *bracket = within;
        if admit.note.is_none() {
            admit.warns = true;
            admit.note = Some(Reason {
                rule,
                sentence: format!(
                    "the exits beyond the order's {} contracts are left out, as they cover nothing",
                    quantick_engine::display::display_decimal(order.quantity),
                ),
                question: None,
            });
        }
        Ok(admit)
    }

    /// The lock's word on giving working order `id` `bracket`: when it
    /// grows exposure and the edit loosens its stop ([`loosens`]), the new
    /// stop judged by the stop rules alone at the order's size. So is an edit
    /// that has its fill replace a stop beside it by a farther one
    /// ([`Self::stop_beside`]), or the position's by fewer ([`Self::uncovers`]) or
    /// by ones that risk more together ([`Self::spreads`]).
    /// An order that adds to nothing is judged by what its contracts risk
    /// together, or by the farthest stop moved away where that is more. A tighter
    /// stop, a stop where there was none to replace, and a target never ask.
    pub(super) fn lock_rebracket(&self, id: OrderId, bracket: &Bracket) -> LockGate {
        let orders = self.venue().working_orders();
        let Some(order) = orders.iter().find(|order| order.id == id) else {
            // Gone already: the venue answers for an unknown order.
            return Ok(Admit::whole(Decimal::ZERO));
        };
        let reference = (order.price)
            .or_else(|| self.mark_price())
            .unwrap_or_default();
        let untells = bracket.outsizes(order.quantity)
            && (!order.bracket.outsizes(order.quantity)
                || slackens(&order.bracket, bracket, order.side));
        if self.locks_beside().is_some()
            && untells
            && (self.growing_entry(order.side, order.quantity, Some(id), None, order.flat_only))
                .is_some()
        {
            return Err(untold());
        }
        let beside = (!order.flat_only && bracket.parts().any(|part| part.stop_loss.is_some()))
            .then(|| self.stop_beside(order, reference, bracket))
            .flatten()
            .map(|stop| Bracket::whole(Some(stop), None));
        let losing = Away::Losing(order.side, reference);
        let spreads = !order.flat_only && self.spreads(order, bracket);
        let takes = !order.flat_only
            && self.uncovers(order.side, order.quantity, Some(&order.bracket), bracket);
        let (from, away) = beside
            .filter(|beside| spreads || loosens(beside, bracket, losing, order.quantity))
            .map_or((order.bracket, Away::Around(reference)), |beside| {
                (beside, losing)
            });
        if !spreads && !takes && !loosens(&from, bracket, away, order.quantity) {
            return Ok(Admit::whole(order.quantity));
        }
        let kept = !takes && !strips(&from, bracket, order.quantity);
        let farthest = reach(bracket, away).filter(|_| kept);
        let stop = stop_points(bracket, Away::Around(reference));
        let entry = self.growing_entry(order.side, order.quantity, Some(id), stop, order.flat_only);
        let kind = QuestionKind::StopLoosened(BracketTarget::Order(id));
        let why = |reason: Reason| {
            if (takes || beside == Some(from)) && !kept {
                takes_stops(reason)
            } else {
                reason
            }
        };
        let mut admit = match entry {
            Some((lock, entry)) => {
                // Filled beside others, its parts would cover other contracts.
                let alone = beside != Some(from)
                    && entry.held.is_zero()
                    && entry.reducing.is_zero()
                    && self.pending(order.side, Some(id)).is_zero()
                    && !bracket.outsizes(order.quantity);
                let farthest = farthest.map(|farthest| {
                    let each = alone.then(|| each_risks(&from, bracket, away, order.quantity));
                    each.flatten().map_or(farthest, |each| each.min(farthest))
                });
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
                    flat_only: order.flat_only,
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

    /// Whether the fill of `order` under the ladder `bracket` has the contracts the
    /// position's own ladder guards risk more together, however near its farthest
    /// stop is, and more than under the ladder the order has.
    fn spreads(&self, order: &Order, bracket: &Bracket) -> bool {
        let held = (self.venue().position()).filter(|open| open.side == order.side);
        held.filter(|open| bracket.is_laddered() && open.stop_loss.is_none())
            .is_some_and(|open| {
                let away = Away::Losing(open.side, open.avg_price);
                let guards = self.guards(open, None);
                let total = open.quantity.saturating_add(order.quantity);
                let left = nearest(bracket, away, total, covered(&guards));
                let has = &order.bracket;
                risk(&left, away) > risk(&guards, away)
                    && (!has.is_laddered()
                        || reach(has, away).is_none()
                        || loosens(has, bracket, away, total))
            })
    }

    /// Whether an add of `quantity` on `side` under the ladder `bracket`, filled,
    /// leaves fewer contracts with a stop than the position's own ladder does, and
    /// than the ladder the add `has` would. One that stops none of them is dropped
    /// by the venue, and the position keeps its own.
    fn uncovers(
        &self,
        side: Side,
        quantity: Decimal,
        has: Option<&Bracket>,
        bracket: &Bracket,
    ) -> bool {
        let held = (self.venue().position()).filter(|open| open.side == side);
        held.filter(|open| bracket.is_laddered() && open.stop_loss.is_none())
            .is_some_and(|open| {
                let total = open.quantity.saturating_add(quantity);
                let stopped = |ladder: &Bracket| total - bare(ladder, total);
                let left = stopped(bracket);
                let had = has.filter(|has| has.is_laddered()).map(stopped);
                !left.is_zero()
                    && left < covered(&self.guards(open, None))
                    && had.is_none_or(|had| had.is_zero() || left < had)
            })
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

    /// The open position as one entry, guarded as it is now.
    pub(super) fn open_as_entry(&self) -> Option<Entry> {
        let open = self.venue().position()?;
        let away = Away::Losing(open.side, open.avg_price);
        let guards = self.guards(open, None);
        let farthest = guards.iter().map(|(_, stop)| away.of(*stop)).max();
        Some(held_entry(
            open,
            farthest.filter(|_| covered(&guards) >= open.quantity),
        ))
    }

    /// How many contracts of `open` each stop guards, the nearest first, with a
    /// ladder's stop `moved` to another price: a whole one guards what no nearer
    /// rung does. Contracts without a stop are not here.
    fn guards(
        &self,
        open: &Position,
        moved: Option<(OrderId, Decimal)>,
    ) -> Vec<(Decimal, Decimal)> {
        let legs = self.venue().working_orders().iter();
        let rungs = legs.filter(|leg| leg.role == OrderRole::StopLoss);
        let mut guards: Vec<_> = rungs
            .filter_map(|leg| {
                let to = moved.filter(|(id, _)| *id == leg.id).map(|(_, to)| to);
                Some((leg.quantity, to.or(leg.price)?))
            })
            .chain(open.stop_loss.map(|stop| (open.quantity, stop)))
            .collect();
        guards.sort_by_key(|(_, stop)| depth(open.side, *stop));
        first(guards, open.quantity)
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
    /// when the contracts guarded now (by a ladder's legs too) risk more under
    /// it together, the new stop judged by the stop rules alone at the
    /// position's whole size, as the entry it was. Both are measured on the loss
    /// side of the average entry, so a stop trailed past it risks nothing and one
    /// flipped back to the loss side asks. The locks beside are asked whenever a
    /// contract's stop moves away, within a profit too. A tighter stop and a stop
    /// where there was none never ask; flat, nothing does.
    pub(super) fn lock_position_stop(&self, bracket: &Bracket) -> LockGate {
        let Some(open) = self.venue().position() else {
            return Ok(Admit::whole(Decimal::ZERO));
        };
        let away = Away::Losing(open.side, open.avg_price);
        let guards = self.guards(open, None);
        let to = bracket.stop_loss();
        let moves_away =
            |from: Decimal| to.is_none_or(|to| depth(open.side, to) > depth(open.side, from));
        if !guards.iter().any(|(_, from)| moves_away(*from)) {
            return Ok(Admit::whole(open.quantity));
        }
        let loosens = to.is_none_or(|to| {
            let there: Vec<_> = guards.iter().map(|(quantity, _)| (*quantity, to)).collect();
            risk(&there, away) > risk(&guards, away)
        });
        let kind = QuestionKind::StopLoosened(BracketTarget::Position);
        let points = to.map(|to| away.of(to));
        let stop = LooserStop {
            kind,
            side: open.side,
            quantity: open.quantity,
            reference: open.avg_price,
            bracket,
            entry: held_entry(open, points),
            farthest: points,
            own: self.open_points().unwrap_or_default(),
            flat_only: false,
        };
        let mut admit = self.judge_held_stop(stop, loosens)?;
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

    /// The trading lock's word on an order of `quantity` on `side` with its exits
    /// and the price they are measured from. Where a part has no stop, those the
    /// others have are judged too, as an edit to them would be, and so are the
    /// position's own that its fill would replace.
    pub(super) fn judge_entry(
        &self,
        side: Side,
        quantity: Decimal,
        except: Option<OrderId>,
        (bracket, reference): (&Bracket, Decimal),
        flat_only: bool,
    ) -> LockGate {
        let away = Away::Around(reference);
        let stop = stop_points(bracket, away);
        let growing = self.growing_entry(side, quantity, except, stop, flat_only);
        let Some((lock, entry)) = growing else {
            return Ok(Admit::whole(quantity));
        };
        let mut admit = gate(quantity, lock.judge(self.lock_at(), Some(&entry)))?;
        // A part that covers nothing, whatever fills before, risks nothing.
        let filled = (entry.exposure - admit.cut).max(admit.quantity);
        let goes = admit.protection(side, bracket).within(filled);
        let takes = !flat_only && self.uncovers(side, admit.quantity, None, &goes);
        let farthest = reach(&goes, away).filter(|_| stop.is_none());
        if !takes && farthest.is_none() {
            return Ok(admit);
        }
        let entry = Entry {
            quantity: admit.quantity,
            ..entry
        };
        let left = farthest.filter(|_| !takes);
        let answer = lock.judge_stop(self.lock_at(), &entry, left, Decimal::ZERO);
        let why = |reason| if takes { takes_stops(reason) } else { reason };
        let stops = gate(admit.quantity, answer).map_err(why)?;
        admit.warns |= stops.warns;
        admit.note = admit.note.or(stops.note.map(why));
        Ok(admit)
    }

    /// The trading lock's word alone on resting `order` where it rests, `None`
    /// when it refuses it.
    pub(super) fn judge_as_entry(&self, order: &Order) -> Option<Admit> {
        let exits = (&order.bracket, order.price.unwrap_or_default());
        let id = Some(order.id);
        (self.judge_entry(order.side, order.quantity, id, exits, order.flat_only)).ok()
    }

    /// The lock to ask and what an order of `quantity` on `side` would do,
    /// as it measures it; `None` without a lock, or when the order would not
    /// open or grow exposure. One that is `flat_only` fills once the position on
    /// the other side is gone.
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
        if open.is_some_and(|open| flat_only && open.side != side) {
            let entry = Entry {
                quantity,
                reducing: Decimal::ZERO,
                held: Decimal::ZERO,
                exposure: self.exposure_after(side, quantity, except),
                stop_points,
            };
            return Some((lock, entry));
        }
        if !self.asks(side, quantity, except, flat_only) {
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
            let money = self.symbol_money().map(CloseMoney::from);
            lock.close_was(RouteAsset { route, asset }, &self.symbol, money);
        }
    }

    /// Say the lock's refusal: a lock script's on the chart's strip, the trading
    /// lock's as the toast, in the route's word.
    pub(super) fn say_lock_refusal(&mut self, refusal: &Reason) {
        self.strip_refusal(refusal);
        self.toast_refusal(&EntryRefusal::Lock(refusal.clone()));
    }

    /// Post `refusal` as the toast, in the route's word, unless a lock script's:
    /// the chart's strip says that one ([`Self::take_lock_words`]).
    pub fn toast_refusal(&mut self, refusal: &EntryRefusal) {
        if !matches!(refusal, EntryRefusal::Lock(reason) if reason.rule == SCRIPT_LOCK) {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: {}", refusal.sentence()));
        }
    }

    /// Say a lock script's `refusal` on the strip of the chart whose order it
    /// was, also of an order whose caller reads the answer itself.
    pub(super) fn strip_refusal(&mut self, refusal: &Reason) {
        if refusal.rule == SCRIPT_LOCK {
            self.say_on_strip(refusal, Level::Block);
        }
    }

    fn say_on_strip(&mut self, reason: &Reason, level: Level) {
        let words = &mut self.outbox.lock_words;
        if words.len() == MAX_LOCK_WORDS {
            words.remove(0);
        }
        words.push(Message {
            from: reason.rule.name,
            text: reason.sentence.clone(),
            level,
        });
        if let Some(asks) = &reason.question
            && self.outbox.lock_asks.len() < MAX_LOCK_WORDS
        {
            let asked = (self.route_kind(), YesNo::clone(asks));
            self.outbox.lock_asks.push(asked);
        }
    }

    /// What the lock scripts said of this account's orders since the last take,
    /// oldest first.
    pub fn take_lock_words(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.outbox.lock_words)
    }

    /// What they asked the trader beside it, oldest first: of the account the
    /// chart still trades.
    pub fn take_lock_asks(&mut self) -> Vec<YesNo> {
        let route = self.route_kind();
        let mut asked = std::mem::take(&mut self.outbox.lock_asks);
        asked.retain(|(of, _)| *of == route);
        asked.into_iter().map(|(_, asks)| asks).collect()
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
            let trimmed = !admit.cut.is_zero();
            if note.rule == SCRIPT_LOCK {
                // Rejected, nothing went: its reason is the toast.
                let rejected = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
                if !events.iter().any(rejected) {
                    self.say_on_strip(
                        note,
                        if admit.warns {
                            Level::Warn
                        } else {
                            Level::Info
                        },
                    );
                }
                return;
            }
            let word = self.route_kind().word();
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

    /// The most an order of `quantity` on `side` may leave there, with every
    /// other entry on that side working or in flight — `except` the one being
    /// judged — filled before it. A position on the other side takes nothing off
    /// an order, only off exits resting there: its stop may fill first, and a
    /// broker caps no order.
    fn exposure_after(&self, side: Side, quantity: Decimal, except: Option<OrderId>) -> Decimal {
        match self.venue().position() {
            Some(open) if open.side == side => {
                open.quantity + quantity + self.pending(side, except)
            }
            // Exits resting close first what no close on its way takes.
            Some(open) => {
                let beside = self.pending(side, except) - self.kept(open);
                quantity + beside.max(self.opening_entries(side, except))
            }
            None => quantity + self.pending(side, except),
        }
    }

    /// The quantity of every entry on `side` working or in flight, but
    /// `except`.
    pub(super) fn pending(&self, side: Side, except: Option<OrderId>) -> Decimal {
        (self.entries(side, except).iter())
            .map(|order| order.quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add)
    }

    /// The quantity of those no position takes off: all but the exits resting there
    /// and the ones filling only while flat, of which one alone ever fills.
    fn opening_entries(&self, side: Side, except: Option<OrderId>) -> Decimal {
        (self.entries(side, except).iter())
            .filter(|order| !order.flat_only)
            .filter(|order| order.kind == EntryKind::Market || !self.rests_as_exit(order.id))
            .map(|order| order.quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add)
    }

    /// The same without the exits resting there: a market order, which rests
    /// nowhere, and one that went as an entry, as it was allowed to open for less.
    pub(super) fn leaving(&self, side: Side, except: Option<OrderId>) -> Decimal {
        (self.entries(side, except).iter())
            .filter(|order| order.kind == EntryKind::Market || !self.rests_as_exit(order.id))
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
            warns: true,
            ..Admit::whole(quantity)
        }),
        Answer::Refuse(refusal) => Err(refusal),
    }
}

/// `reason` against exits with a part that has no stop, where the fill takes the
/// stops of what is open: read alone, that part takes nothing away.
fn takes_stops(mut reason: Reason) -> Reason {
    reason.sentence = format!(
        "filled, these exits replace the stops already there and one part has none - {}",
        reason.sentence
    );
    reason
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

/// How far down the losing side of a `side` position `stop` sits, past the
/// entry or not: more is farther away.
fn depth(side: Side, stop: Decimal) -> Decimal {
    match side {
        Side::Buy => -stop,
        Side::Sell => stop,
    }
}

/// The decimals of the points a contract risks when a ladder's differ.
const RISK_DECIMALS: u32 = 8;

/// What contracts, each lot with its stop, risk together, measured `away`.
fn risk(guards: &[(Decimal, Decimal)], away: Away) -> Decimal {
    (guards.iter())
        .map(|(quantity, stop)| quantity.saturating_mul(away.of(*stop)))
        .fold(Decimal::ZERO, Decimal::saturating_add)
}

/// How many contracts `guards` cover.
fn covered(guards: &[(Decimal, Decimal)]) -> Decimal {
    guards.iter().map(|(quantity, _)| *quantity).sum()
}

/// The open position as the entry it was, its stop `stop_points` away.
fn held_entry(open: &Position, stop_points: Option<Decimal>) -> Entry {
    Entry {
        quantity: open.quantity,
        reducing: Decimal::ZERO,
        held: Decimal::ZERO,
        exposure: open.quantity,
        stop_points,
    }
}

/// Whether `to` protects less of `quantity` than `from`, measured `away`:
/// every stop gone, more contracts without one, the farthest moved farther, or
/// more risked by as many contracts as `from` covers.
fn loosens(from: &Bracket, to: &Bracket, away: Away, quantity: Decimal) -> bool {
    match (reach(from, away), reach(to, away)) {
        (Some(_), None) => true,
        (Some(was), Some(now)) => {
            let covered = quantity - bare(from, quantity);
            let risks = |bracket: &Bracket| risk(&nearest(bracket, away, quantity, covered), away);
            now > was || strips(from, to, quantity) || risks(to) > risks(from)
        }
        (None, _) => false,
    }
}

/// The points a contract of an order of `quantity` risks once its exits go from
/// `from` to `to`, measured `away`: what all of them risk shared out, or the
/// farthest stop moved away where that is more. `None` where one has no stop.
fn each_risks(from: &Bracket, to: &Bracket, away: Away, quantity: Decimal) -> Option<Decimal> {
    let was = nearest(from, away, quantity, quantity);
    let now = nearest(to, away, quantity, quantity);
    if covered(&now) < quantity {
        return None;
    }
    let mut before = Decimal::ZERO;
    let mut moved = Decimal::ZERO;
    for (contracts, stop) in &now {
        // The nearest of the stops the same contracts had.
        let mut ahead = before;
        let old = was.iter().find(|(old, _)| {
            ahead -= old;
            ahead < Decimal::ZERO
        });
        if old.is_none_or(|(_, old)| away.of(*old) < away.of(*stop)) {
            moved = moved.max(away.of(*stop));
        }
        before += contracts;
    }
    let each = risk(&now, away).checked_div(quantity)?;
    // Rounded down, so that a loss exactly at the limit goes.
    Some(moved.max(each.trunc_with_scale(RISK_DECIMALS)))
}

/// Whether `to` is not `from` part for part with every stop of the `side` order
/// where it was or closer. Another size or number of parts moves what the ones
/// beyond the order cover.
fn slackens(from: &Bracket, to: &Bracket, side: Side) -> bool {
    let closer = |was: &ExitPart, now: &ExitPart| {
        let stop = |part: &ExitPart| part.stop_loss.map(|stop| depth(side, stop));
        was.quantity == now.quantity
            && stop(was).is_none_or(|was| stop(now).is_some_and(|now| now <= was))
    };
    to.parts().count() != from.parts().count()
        || !(from.parts().zip(to.parts())).all(|(was, now)| closer(was, now))
}

/// The stops of the `covered` contracts of `quantity` that `bracket` guards
/// nearest, measured `away`.
fn nearest(
    bracket: &Bracket,
    away: Away,
    quantity: Decimal,
    covered: Decimal,
) -> Vec<(Decimal, Decimal)> {
    let parts = bracket.fitted_parts(quantity).into_iter();
    let mut guards: Vec<_> = parts
        .filter_map(|part| Some((part.quantity?, part.stop_loss?)))
        .collect();
    guards.sort_by_key(|(_, stop)| away.of(*stop));
    first(guards, covered)
}

/// The first `contracts` of `guards`.
fn first(mut guards: Vec<(Decimal, Decimal)>, contracts: Decimal) -> Vec<(Decimal, Decimal)> {
    let mut left = contracts;
    for (quantity, _) in &mut guards {
        *quantity = left.min(*quantity);
        left -= *quantity;
    }
    guards.retain(|(quantity, _)| *quantity > Decimal::ZERO);
    guards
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
