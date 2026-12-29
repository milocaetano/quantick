//! [`BookCommand::BarBook`](super::BookCommand::BarBook): the book facts of
//! bars ([`bar_book`]), answered on the asker's own channel.
//!
//! Contract:
//! - Every ask is answered once, on its own [`Reply`], never through the
//!   latest-wins mailbox: two bars closing in one cycle both get theirs.
//! - An ask that does not [`settle`](BarBookAsk::settle) is answered as the
//!   worker applies it. One that settles waits until its facts are final,
//!   or until either stream has reached its close plus [`SETTLE_CAP_MS`],
//!   then answers with `is_final` as it stands. The wait is in event time: a
//!   cycle that brings no data cannot change the answer, so none is checked.
//!   A quiet market releases nothing, so an asker whose own work waits on a
//!   held bar settles it at once ([`BookCommand::SettleBarBooks`](super::BookCommand::SettleBarBooks)).
//! - A worker that is gone drops the reply and the sender in it, which its
//!   asker reads as an answer that will never come.

use std::ops::{Range, RangeInclusive};

use quantick_orderflow_core::bar_book::{
    BarBook, BarBookCaps, MAX_BAR_EVENTS, bar_book, forming_book,
};
use rust_decimal::Decimal;

use crate::engine::BookEngine;

/// How far past a settling bar's close either stream may run before it is
/// answered not final: a slow or silent book costs about this much market
/// time.
pub const SETTLE_CAP_MS: i64 = 1_000;

/// One bar to read: its time `[open, close)` and its price range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarSpan {
    pub time: Range<i64>,
    pub prices: RangeInclusive<Decimal>,
}

/// The facts of one [`BarSpan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarBookAnswer {
    pub book: BarBook,
    /// The base price bucket the facts are kept at: each level's price is a
    /// bucket's lower edge.
    pub bucket: Decimal,
    /// The book's latest event time when it answered: the book in force past
    /// it is not known yet, whatever the levels list.
    pub book_clock_ms: Option<i64>,
}

/// Which of a bar's events ([`BarBook::events`]) an ask reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskEvents {
    /// None: the ask costs no more than its book facts.
    No,
    /// Every one, beside the closed bars' book facts.
    Whole,
    /// Those of a forming bar from `from_ms` on, and nothing else
    /// ([`forming_book`]).
    Forming { from_ms: i64 },
}

/// What an asker does with its answers, given in span order, each read only
/// when taken. It runs once, on the book worker: a long history's facts are
/// read into the asker's own shape here, one bar at a time, never on the UI
/// thread and never all held twice.
pub struct Reply(Box<ReplyFn>);

type ReplyFn = dyn Fn(&mut dyn Iterator<Item = BarBookAnswer>) + Send;

impl Reply {
    pub fn new(take: impl Fn(&mut dyn Iterator<Item = BarBookAnswer>) + Send + 'static) -> Self {
        Self(Box::new(take))
    }

    pub fn send(&self, answers: impl IntoIterator<Item = BarBookAnswer>) {
        (self.0)(&mut answers.into_iter());
    }
}

/// Bars to read, answered on `reply` in span order.
pub struct BarBookAsk {
    pub spans: Vec<BarSpan>,
    pub events: AskEvents,
    /// A live closing bar: answer once final, within [`SETTLE_CAP_MS`].
    pub settle: bool,
    pub reply: Reply,
}

/// The settling asks a worker holds, oldest first.
#[derive(Default)]
pub(super) struct ParkedAsks(Vec<BarBookAsk>);

impl ParkedAsks {
    /// Answer `ask` now, or hold it until it settles.
    pub(super) fn take(&mut self, engine: &BookEngine, ask: BarBookAsk) {
        if !ask.settle || settled(engine, &ask) {
            answer(engine, ask);
        } else {
            self.0.push(ask);
        }
    }

    /// Answer every held ask that has settled; with `all`, every one.
    pub(super) fn answer_settled(&mut self, engine: &BookEngine, all: bool) {
        if self.0.is_empty() {
            return;
        }
        let (ready, held): (Vec<_>, Vec<_>) = std::mem::take(&mut self.0)
            .into_iter()
            .partition(|ask| all || settled(engine, ask));
        self.0 = held;
        ready.into_iter().for_each(|ask| answer(engine, ask));
    }
}

/// Whether every span of `ask` is final, or a stream ran past the cap.
fn settled(engine: &BookEngine, ask: &BarBookAsk) -> bool {
    let Some(close) = ask.spans.iter().map(|span| span.time.end).max() else {
        return true;
    };
    let meta = engine.flow_read().meta();
    let reach = meta.correlation_ms.max(0);
    let complete = meta.complete_through_ms;
    let newest = engine.newest_stream_ms();
    complete.is_some_and(|through| through >= close.saturating_add(reach))
        || newest.is_some_and(|at| at >= close.saturating_add(SETTLE_CAP_MS))
}

fn answer(engine: &BookEngine, ask: BarBookAsk) {
    let read = engine.flow_read();
    let bucket = read.meta().base_grouping;
    let book_clock_ms = engine.book_clock_ms();
    let answers = (ask.spans.into_iter()).map(|span| BarBookAnswer {
        book: match ask.events {
            AskEvents::Forming { from_ms } => {
                forming_book(read, span.time, from_ms, &span.prices, MAX_BAR_EVENTS)
            }
            events => {
                let caps = BarBookCaps {
                    events: (events == AskEvents::Whole).then_some(MAX_BAR_EVENTS),
                    ..BarBookCaps::default()
                };
                bar_book(read, span.time, span.prices, caps)
            }
        },
        bucket,
        book_clock_ms,
    });
    ask.reply.send(answers);
}
