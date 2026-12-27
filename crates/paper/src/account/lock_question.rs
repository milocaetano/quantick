//! What each new entry or loosened stop would ask a script lock.
//!
//! Contract: while [`PaperAccount::record_lock_questions`] is on, every order
//! the trading lock lets go that opens or grows a position, and every stop
//! moved away or removed, leaves one [`LockQuestion`] for the host to take.
//! Its facts are copied before the order is sent and it is queued after, so
//! nothing here delays, changes or refuses an order; what the venue answers
//! is not part of it, so an order the venue then refuses has left one too.
//! A close, a cancel, a tighter stop and an order that only reduces leave
//! none. A fact the account does not know carries its reason ([`Unknown`]),
//! never a zero or an empty list. Off until asked, and then nothing is built.

use std::collections::VecDeque;

use quantick_engine::Side;
use quantick_trading::{Bracket, BracketTarget, Order, OrderId, Position};
use rust_decimal::Decimal;

use super::PaperAccount;
use crate::route::Route;
use crate::trading_lock::{AssetDay, DayUnknown};

/// Questions kept while nobody takes them; the oldest goes first.
pub const MAX_LOCK_QUESTIONS: usize = 64;

/// Why a fact of a [`LockQuestion`] is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unknown {
    /// No price was seen yet.
    NoPrice,
    /// The broker lists a position that could not be read.
    PositionUnreadable,
    /// The broker shows it only as it was read last.
    OnlyLastRead,
    /// The broker cannot say: no link, or reconnecting.
    BrokerCannotSay,
    /// The host named no asset yet.
    NoAsset,
    /// The account answers to no trading lock, which keeps the day.
    NoTradingLock,
    /// The trading lock does not know the day.
    Day(DayUnknown),
}

/// What was asked of the account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionKind {
    /// A new order.
    Entry,
    /// This working order moved to another price.
    Reprice(OrderId),
    /// The stop of a working order or of the open position moved away or removed.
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
    /// Counts up for the account's life; a gap is a question dropped.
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
    /// The protection asked for, whole.
    pub bracket: Bracket,
    pub mark: Result<Decimal, Unknown>,
    /// The market's own time of that price.
    pub mark_ms: Result<i64, Unknown>,
    /// `Ok(None)` is known flat.
    pub position: Result<Option<HeldPosition>, Unknown>,
    /// The entries resting; one being changed is here as it stood.
    pub working: Result<Vec<Order>, Unknown>,
    /// The entries sent and not answered.
    pub unanswered_entries: Result<Vec<Order>, Unknown>,
    /// How many other actions are not answered, a close on its way included.
    pub unanswered_others: Result<usize, Unknown>,
    pub day: Result<AssetDay, Unknown>,
    /// The time the host told the trading lock last.
    pub told_ms: Result<i64, Unknown>,
}

/// The questions waiting for the host.
#[derive(Debug, Default)]
pub(super) struct LockQuestions {
    on: bool,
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
    ) -> Option<Box<LockQuestion>> {
        if !self.lock_questions.on || !self.leaves_contracts_open(kind, side, admitted) {
            return None;
        }
        let venue = self.venue();
        let at = self.lock_at();
        let lock = self.trading_lock().ok_or(Unknown::NoTradingLock);
        let read = self.orders_read();
        let entries = self.unanswered_entries();
        let others = venue.in_flight().saturating_sub(entries.len());
        Some(Box::new(LockQuestion {
            id: self.lock_questions.next_id,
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
            working: read.clone().map(|()| self.working(false)),
            unanswered_entries: read.clone().map(|()| entries),
            unanswered_others: read.map(|()| others),
            day: (lock.clone()).and_then(|lock| lock.asset_day(at).map_err(Unknown::Day)),
            told_ms: lock.and_then(|lock| lock.told_ms().map_err(Unknown::Day)),
        }))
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

    /// Whether `quantity` on `side` leaves contracts open once the entries
    /// ahead of it filled. Unlike [`Self::grows_exposure`], the position's own
    /// stops and targets are not ahead of it: they close, never open.
    fn leaves_contracts_open(&self, kind: QuestionKind, side: Side, quantity: Decimal) -> bool {
        let except = match kind {
            QuestionKind::Entry => None,
            QuestionKind::Reprice(id) | QuestionKind::StopLoosened(BracketTarget::Order(id)) => {
                Some(id)
            }
            QuestionKind::StopLoosened(BracketTarget::Position) => return true,
        };
        let entries = self.pending(side, except, |order| !order.is_protective());
        (self.venue().position())
            .is_none_or(|open| open.side == side || quantity + entries > open.quantity)
    }

    /// Whether the venue's orders are known as they stand now.
    fn orders_read(&self) -> Result<(), Unknown> {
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
        self.orders_read()?;
        Ok(self.venue().position().map(|position| HeldPosition {
            position: position.clone(),
            protection: self.working(true),
        }))
    }

    /// The working orders that protect the position, or those that do not.
    fn working(&self, protective: bool) -> Vec<Order> {
        let orders = self.venue().working_orders().iter();
        (orders.filter(|order| order.is_protective() == protective))
            .cloned()
            .collect()
    }

    fn unanswered_entries(&self) -> Vec<Order> {
        let venue = self.venue();
        let mut ids = Vec::new();
        venue.in_flight_entries(&mut ids);
        (ids.into_iter().filter_map(|id| venue.in_flight_entry(id)))
            .cloned()
            .collect()
    }
}
