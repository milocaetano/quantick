//! The events of a pane's forming bar, for scripts that read `book.events`.
//!
//! Contract:
//! - A preview never waits. It is given the newest answer that has arrived,
//!   `null` before the first, and asks for what came since: one ask in
//!   flight, so a slow book worker is never sent a second behind it.
//! - What it lists is provisional: a late print or a price new to the bar can
//!   still change it. The closed bar is read whole and replaces it.

use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use quantick_indicators::FootprintBar;
use quantick_indicators::script_flow::{Book, ScriptBook};
use quantick_orderflow::bar_book::MAX_BAR_EVENTS;
use quantick_orderflow::book_worker::{AskEvents, BarBookAnswer, BarBookAsk, BarSpan};
use rust_decimal::Decimal;

use super::{script_book, span};

/// One forming bar's events so far. The owner starts afresh at every close.
#[derive(Default)]
pub(super) struct FormingEvents {
    known: Option<Known>,
    asked: Option<Asked>,
}

struct Known {
    open_ms: i64,
    /// The bar's range when its events were read: a wider one needs them all
    /// again.
    prices: RangeInclusive<Decimal>,
    /// The last instant read; `None` where the events are not known.
    through_ms: Option<i64>,
    book: Arc<ScriptBook>,
}

struct Asked {
    span: BarSpan,
    from_ms: i64,
    answer: Receiver<Vec<BarBookAnswer>>,
}

impl FormingEvents {
    /// Give `bar` what is known of it, and the ask for the rest, if one is
    /// due.
    pub(super) fn give(&mut self, bar: &mut FootprintBar) -> Option<BarBookAsk> {
        self.collect();
        let span = span(bar);
        self.known.take_if(|known| known.open_ms != span.time.start);
        if let Some(known) = &self.known {
            bar.flow.book = Book::Given(Arc::clone(&known.book));
        }
        if self.asked.is_some() {
            return None;
        }
        let known = (self.known.as_ref()).filter(|known| known.prices == span.prices);
        // The first events by time are listed: later ones change nothing.
        if known.is_some_and(|known| full(&known.book)) {
            return None;
        }
        // The last instant is read again: more of it may have come.
        let from_ms = known
            .and_then(|known| known.through_ms)
            .unwrap_or(span.time.start);
        let (reply, answer) = channel();
        self.asked = Some(Asked {
            span: span.clone(),
            from_ms,
            answer,
        });
        Some(BarBookAsk {
            spans: vec![span],
            events: AskEvents::Forming { from_ms },
            settle: false,
            reply,
        })
    }

    /// Take the answer in flight, if it has come.
    fn collect(&mut self) {
        let Some(asked) = &self.asked else {
            return;
        };
        let answer = match asked.answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => None,
            Ok(answers) => answers.into_iter().next(),
        };
        let Some(asked) = self.asked.take() else {
            return;
        };
        // A worker that is gone knows nothing: the bar reads pending.
        let before = self.known.take();
        self.known = answer.map(|answer| joined(before, &asked, &answer));
    }
}

fn full(book: &ScriptBook) -> bool {
    book.events.as_ref().is_some_and(|events| events.truncated)
}

/// The bar's events with `answer`, which read them from `asked.from_ms` on.
fn joined(before: Option<Known>, asked: &Asked, answer: &BarBookAnswer) -> Known {
    let mut book = script_book(answer, &asked.span);
    let mut through_ms = answer.book.events.as_ref().map(|events| events.through_ms);
    let before = before.filter(|_| asked.from_ms > asked.span.time.start);
    match (&mut book.events, before) {
        (Some(events), Some(before)) => {
            let mut whole = Arc::unwrap_or_clone(before.book);
            if let Some(earlier) = &mut whole.events {
                let settled = (earlier.list).partition_point(|event| event.time_ms < asked.from_ms);
                earlier.list.truncate(settled);
                earlier.list.append(&mut events.list);
                events.truncated |= earlier.list.len() > MAX_BAR_EVENTS;
                earlier.list.truncate(MAX_BAR_EVENTS);
                std::mem::swap(&mut events.list, &mut earlier.list);
            }
        }
        // Every forming bar holds a print: an empty list has not read it.
        (Some(events), None) if events.list.is_empty() => {
            book.events = None;
            through_ms = None;
        }
        _ => {}
    }
    Known {
        open_ms: asked.span.time.start,
        prices: asked.span.prices.clone(),
        through_ms,
        book: Arc::new(book),
    }
}

#[cfg(test)]
#[path = "forming_events_tests.rs"]
mod tests;
