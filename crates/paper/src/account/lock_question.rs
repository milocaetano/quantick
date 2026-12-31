//! What each new entry or loosened stop would ask a script lock.
//!
//! Contract: while [`PaperAccount::record_lock_questions`] is on, every order
//! the trading lock lets go that opens or grows a position, and every stop
//! edited farther away or off, leaves one [`LockQuestion`] for the host to take.
//! Its facts are copied before the order is sent and it is queued after, so
//! nothing here delays, changes or refuses an order; what the order is answered
//! is not part of it, so one refused after the lock let it go has left one too.
//! A working order's stop is farther away when its farthest one is, when its
//! stops risk more together or when a part is left without one, as the lock
//! measures it; the position's, when any contract's is, within a profit too.
//! A close, a cancel (of a ladder's own stop too), a tighter stop and an order
//! that only reduces leave none; one still working when the position it reduced
//! is gone leaves one then, if the lock lets it stay. While a close is on its way or the venue is not
//! known, an opposite order may open, and asks; one that fills only while flat
//! always does, and against the position open it is told flat, as it will find the
//! account. A fact the account does not know
//! carries its reason ([`Unknown`]), never a zero or an empty list. Off until
//! asked, and then nothing is built.

use std::collections::VecDeque;

use quantick_engine::Side;
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{Bracket, BracketTarget, BrokerVenue, Order, OrderId, Position, TradeMode};
use rust_decimal::Decimal;

use super::PaperAccount;
use crate::kept_day::CloseMoney;
use crate::route::Route;
use crate::trading_lock::{AccountDay, AssetDay, ClockTime, DayUnknown, LockHandle};

/// Questions kept while nobody takes them; the oldest goes first.
pub const MAX_LOCK_QUESTIONS: usize = 64;

/// Why a fact of a [`LockQuestion`] is not known, in the words a script lock
/// reads after "is not known: ".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Unknown {
    #[error("no price was seen yet")]
    NoPrice,
    #[error("the broker lists a position that could not be read")]
    PositionUnreadable,
    #[error("the broker shows it only as it was last read, not as it stands now")]
    OnlyLastRead,
    #[error("the broker cannot say now, as it is not connected")]
    BrokerCannotSay,
    #[error("an order sent to the broker got no clear answer and may be live")]
    OrderInDoubt,
    #[error("the chart has named no asset yet")]
    NoAsset,
    #[error("this account has no trading lock, which keeps the day")]
    NoTradingLock,
    #[error("{0}")]
    Day(DayUnknown),
    #[error("{0} has no point value: set it in the ticket's risk settings")]
    NoPointValue(String),
}

/// What was asked of the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// A new order.
    Entry,
    /// This working order given a price, or left without the position it reduced.
    Reprice(OrderId),
    /// The stop of the open position or of a working entry moved away or
    /// removed; or the order is a ladder's own stop, found in
    /// [`HeldPosition::protection`], moved away.
    StopLoosened(BracketTarget),
}

/// The open position and every order that protects it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldPosition {
    /// Its own `stop_loss` is `None` while a ladder's orders carry the stops.
    pub position: Position,
    /// The working stops and targets, each with its size.
    pub protection: Vec<Order>,
}

/// One new entry or loosened stop, and what the account knew before sending it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockQuestion {
    /// Counts up for the account's life; a gap is a question never taken.
    pub id: u64,
    pub kind: QuestionKind,
    pub route: Route,
    pub asset: Result<String, Unknown>,
    pub symbol: String,
    pub side: Side,
    /// The quantity asked for.
    pub asked: Decimal,
    /// The quantity the trading lock let go.
    pub admitted: Decimal,
    /// Where stops are measured from: the order's price, the last price for a
    /// market order, the average entry for the open position.
    pub price: Result<Decimal, Unknown>,
    /// The protection it goes with, whole; that one part alone when a ladder's
    /// own stop moves.
    pub bracket: Bracket,
    pub mark: Result<Decimal, Unknown>,
    /// The market's own time of that price.
    pub mark_ms: Result<i64, Unknown>,
    /// `Ok(None)` is known flat, or to be flat before the order can fill.
    pub position: Result<Option<HeldPosition>, Unknown>,
    /// The entries resting, answered by the venue; one being changed is here as it stood.
    pub working: Result<Vec<Order>, Unknown>,
    /// The entries sent and not answered, resting ones included.
    pub unanswered_entries: Result<Vec<Order>, Unknown>,
    /// How many other actions that may change the position are not answered: a
    /// close on its way, never a price or a stop on its way to change.
    pub unanswered_others: Result<usize, Unknown>,
    pub day: Result<AssetDay, Unknown>,
    /// The day's closed money on every asset of the route, in the symbol's
    /// currency.
    pub account: Result<AccountDay, Unknown>,
    /// The time the host told the trading lock last.
    pub told_ms: Result<i64, Unknown>,
    /// The local time of day told with it.
    pub told_time: Result<ClockTime, Unknown>,
}

impl LockQuestion {
    /// This question as its order fills: one that is `flat_only` never meets a
    /// position of the other side, and opens once that is gone.
    pub(super) fn when_filled(mut self, flat_only: bool) -> Self {
        let side = self.side;
        let meets = |held: &HeldPosition| !flat_only || held.position.side == side;
        self.position = self.position.map(|held| held.filter(meets));
        self
    }
}

/// The questions waiting for the host.
#[derive(Debug, Default)]
pub(super) struct LockQuestions {
    pub(super) on: bool,
    next_id: u64,
    waiting: VecDeque<LockQuestion>,
    dropped: u64,
}

impl PaperAccount {
    /// Record what each new entry or loosened stop would ask a script lock,
    /// or stop and forget what waits. No order changes either way.
    pub fn record_lock_questions(&mut self, on: bool) {
        self.lock_questions.on = on;
        if !on {
            self.lock_questions.waiting = VecDeque::new();
            self.lock_questions.dropped = 0;
        }
    }

    /// The questions since the last take, oldest first, and how many older
    /// ones were dropped over [`MAX_LOCK_QUESTIONS`].
    pub fn take_lock_questions(&mut self) -> (Vec<LockQuestion>, u64) {
        let questions = &mut self.lock_questions;
        (
            std::mem::take(&mut questions.waiting).into(),
            std::mem::take(&mut questions.dropped),
        )
    }

    /// The question an order about to go raises: `asked` contracts on `side`,
    /// of which the lock let `admitted` go. `reference` is zero where the
    /// caller has no price.
    pub(super) fn lock_question(
        &self,
        kind: QuestionKind,
        side: Side,
        (asked, admitted): (Decimal, Decimal),
        reference: Decimal,
        bracket: &Bracket,
        flat_only: bool,
    ) -> Option<Box<LockQuestion>> {
        // On a chart standing by for a broker armed elsewhere no entry is sent.
        let opens = flat_only || self.leaves_contracts_open(kind, side, admitted);
        let unsent = kind == QuestionKind::Entry && self.venue.standing_by().is_some();
        if !self.lock_questions.on || unsent || !opens {
            return None;
        }
        let id = self.lock_questions.next_id;
        let question = self.whole_question(id, kind, side, (asked, admitted), reference, bracket);
        Some(Box::new(question.when_filled(flat_only)))
    }

    /// Everything known of an order about to go, as question `id`: `asked`
    /// contracts on `side`, of which `admitted` are to go. `reference` is zero
    /// where the caller has no price.
    pub(super) fn whole_question(
        &self,
        id: u64,
        kind: QuestionKind,
        side: Side,
        (asked, admitted): (Decimal, Decimal),
        reference: Decimal,
        bracket: &Bracket,
    ) -> LockQuestion {
        let venue = self.venue();
        let at = self.lock_at();
        let lock = self.trading_lock().ok_or(Unknown::NoTradingLock);
        // Whose day it is, is not known until the broker said.
        let account =
            (self.broker().filter(|_| self.broker_shown())).and_then(BrokerVenue::account);
        let whose = match self.venue_read() {
            Ok(()) if account.is_some_and(|facts| facts.trade_mode == TradeMode::Unknown) => {
                Err(Unknown::BrokerCannotSay)
            }
            read => read,
        };
        let read = self.orders_read();
        let entries = self.unanswered_entries();
        let others = venue.in_flight().saturating_sub(entries.len());
        let others = others.max(self.closes_in_flight());
        LockQuestion {
            id,
            kind,
            route: at.route,
            asset: match at.asset {
                "" => Err(Unknown::NoAsset),
                asset => Ok(asset.to_owned()),
            },
            symbol: self.symbol.clone(),
            side,
            asked,
            admitted,
            price: (!reference.is_zero())
                .then_some(reference)
                .ok_or(Unknown::NoPrice),
            bracket: *bracket,
            mark: venue.mark_price().ok_or(Unknown::NoPrice),
            mark_ms: venue.mark_timestamp_ms().ok_or(Unknown::NoPrice),
            position: self.held_position(),
            working: read
                .clone()
                .map(|()| self.working(|order| !order.is_protective() && !self.unanswered(order))),
            unanswered_entries: read.clone().map(|()| entries),
            unanswered_others: read.map(|()| others),
            // What an account that names no asset closed is not the asset's day.
            day: whose
                .and(lock.clone())
                .and_then(|lock| lock.asset_day(at).map_err(Unknown::Day))
                .and_then(|day| match at.asset {
                    "" => Err(Unknown::NoAsset),
                    _ => Ok(day),
                }),
            account: lock
                .clone()
                .and_then(|lock| self.account_money(lock, at.route)),
            told_ms: (lock.clone()).and_then(|lock| lock.told_ms().map_err(Unknown::Day)),
            told_time: lock.and_then(|lock| lock.told_time().map_err(Unknown::Day)),
        }
    }

    fn account_money(&self, lock: &LockHandle, route: Route) -> Result<AccountDay, Unknown> {
        let own = self.symbol_money();
        let own = own.ok_or_else(|| Unknown::NoPointValue(self.symbol.clone()))?;
        let book = |symbol: &str| self.pnl_book().money(symbol).map(CloseMoney::from);
        let rules = self.pnl_settings().catalog.currencies();
        (lock.account_day(route, &own.currency, book, rules)).map_err(Unknown::Day)
    }

    /// Keep the question of an order that went.
    pub(super) fn queue_lock_question(&mut self, question: &LockQuestion) {
        let questions = &mut self.lock_questions;
        questions.next_id += 1;
        if questions.waiting.len() == MAX_LOCK_QUESTIONS {
            questions.waiting.pop_front();
            questions.dropped += 1;
        }
        questions.waiting.push_back(question.clone());
    }

    /// Whether `quantity` on `side` leaves contracts open once the orders
    /// ahead of it filled, exits resting there aside. A position not known as it stands now, or with a
    /// close or an order in doubt on its way, may be gone, so then it does.
    fn leaves_contracts_open(&self, kind: QuestionKind, side: Side, quantity: Decimal) -> bool {
        let except = match kind {
            QuestionKind::Entry => None,
            QuestionKind::Reprice(id) | QuestionKind::StopLoosened(BracketTarget::Order(id)) => {
                Some(id)
            }
            QuestionKind::StopLoosened(BracketTarget::Position) => return true,
        };
        let entries = self.leaving(side, except);
        let known = (self.venue().position())
            .filter(|_| self.orders_read().is_ok() && self.closes_in_flight() == 0);
        quantity > Decimal::ZERO
            && known.is_none_or(|open| {
                open.side == side || quantity.saturating_add(entries) > open.quantity
            })
    }

    /// Whether the venue's orders are known: the position still reads while an
    /// order is in doubt, they do not.
    fn orders_read(&self) -> Result<(), Unknown> {
        self.venue_read()?;
        let broker = self.broker().filter(|_| self.broker_shown());
        let report = broker.map(BrokerVenue::reconcile).unwrap_or_default();
        let doubt = |line: &Mismatch| line.is_doubt() && line.symbol == self.symbol;
        if report.unacked().any(doubt) {
            return Err(Unknown::OrderInDoubt);
        }
        Ok(())
    }

    /// Whether the venue is known as it stands now.
    fn venue_read(&self) -> Result<(), Unknown> {
        if self.last_read() {
            return Err(Unknown::OnlyLastRead);
        }
        if self.cannot_write() {
            return Err(Unknown::BrokerCannotSay);
        }
        Ok(())
    }

    fn held_position(&self) -> Result<Option<HeldPosition>, Unknown> {
        if self.venue().position_unknown() {
            return Err(Unknown::PositionUnreadable);
        }
        self.venue_read()?;
        Ok(self.venue().position().map(|position| HeldPosition {
            position: position.clone(),
            protection: self.working(Order::is_protective),
        }))
    }

    fn working(&self, wanted: impl Fn(&Order) -> bool) -> Vec<Order> {
        let orders = self.venue().working_orders().iter();
        orders.filter(|order| wanted(order)).cloned().collect()
    }

    /// Whether a resting entry is sent and the broker gave it no ticket yet.
    fn unanswered(&self, order: &Order) -> bool {
        let ticket = self.venue_ref(BracketTarget::Order(order.id));
        self.broker_shown() && !order.is_protective() && ticket.is_none()
    }

    fn unanswered_entries(&self) -> Vec<Order> {
        let venue = self.venue();
        let mut ids = Vec::new();
        venue.in_flight_entries(&mut ids);
        (ids.into_iter().filter_map(|id| venue.in_flight_entry(id)))
            .cloned()
            .chain(self.working(|order| self.unanswered(order)))
            .collect()
    }
}
