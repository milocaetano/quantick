//! The events of a pane's forming bar, for scripts that read `book.events`.
//!
//! Contract:
//! - A preview never waits. It is given the newest answer that has arrived,
//!   `null` before the first, and asks for what came since: one ask in
//!   flight, so a slow book worker is never sent a second behind it.
//! - What it lists is provisional: a late print or a price new to the bar can
//!   still change it. The closed bar is read whole and replaces it.
//! - Only `events` differ from a bar given nothing: a script that names only
//!   `book` reads the same forming bar whatever its neighbours name.

use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use quantick_indicators::FootprintBar;
use quantick_indicators::script_flow::{Book, BookEvents, BookState, EventsMissing, ScriptBook};
use quantick_orderflow::bar_book::MAX_BAR_EVENTS;
use quantick_orderflow::book_worker::{AskEvents, BarBookAsk, BarSpan, Reply};
use rust_decimal::Decimal;

use super::{script_events, span};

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
    answer: Receiver<Answer>,
}

/// The events read, or why there are none, and the last instant read.
struct Answer {
    events: Result<BookEvents, EventsMissing>,
    through_ms: Option<i64>,
}

impl FormingEvents {
    /// Give `bar` what is known of it, and the ask for the rest, if one is
    /// due.
    pub(super) fn give(&mut self, bar: &mut FootprintBar) -> Option<BarBookAsk> {
        self.collect();
        let span = span(bar);
        self.known.take_if(|known| known.open_ms != span.time.start);
        if bar.flow.gap != Some(false) {
            // Nothing read could be listed, so nothing is asked.
            let mut book = pending(Err(EventsMissing::Book(BookState::Pending)));
            if let Some(known) = &self.known
                && let Err(missing) = known.book.events
            {
                book.events = Err(missing);
            }
            book.check_trade_feed(bar.flow.gap);
            bar.flow.book = Book::Given(Arc::new(book));
            return None;
        }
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
        let asked = span.clone();
        let reply = Reply::new(move |answers| {
            let answer = answers.next().map(|answer| Answer {
                events: script_events(&answer, &asked),
                through_ms: answer.book.events.map(|events| events.through_ms),
            });
            // A pane that left wants no answer.
            let _ = answer.map(|answer| reply.send(answer));
        });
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
            Ok(answer) => Some(answer),
        };
        let Some(asked) = self.asked.take() else {
            return;
        };
        // A worker that is gone knows nothing: the bar reads pending.
        let before = self.known.take();
        self.known = answer.map(|answer| joined(before, &asked, answer));
    }
}

fn full(book: &ScriptBook) -> bool {
    book.events.as_ref().is_ok_and(|events| events.truncated)
}

/// A forming bar's facts: its events and nothing else.
fn pending(events: Result<BookEvents, EventsMissing>) -> ScriptBook {
    ScriptBook {
        events: events.map(Arc::new),
        ..ScriptBook::state_only(BookState::Pending, false)
    }
}

/// The bar's events with `answer`, which read them from `asked.from_ms` on.
fn joined(before: Option<Known>, asked: &Asked, answer: Answer) -> Known {
    let Answer {
        mut events,
        mut through_ms,
    } = answer;
    let before = before.filter(|_| asked.from_ms > asked.span.time.start);
    match (&mut events, before) {
        (Ok(events), Some(before)) => {
            if let Ok(earlier) = Arc::unwrap_or_clone(before.book).events {
                let mut earlier = Arc::unwrap_or_clone(earlier);
                let settled = (earlier.list).partition_point(|event| event.time_ms < asked.from_ms);
                earlier.list.truncate(settled);
                earlier.list.append(&mut events.list);
                events.truncated |= earlier.list.len() > MAX_BAR_EVENTS;
                earlier.list.truncate(MAX_BAR_EVENTS);
                events.list = earlier.list;
            }
        }
        // Every forming bar holds a print: an empty list has not read it.
        (Ok(read), None) if read.list.is_empty() => {
            events = Err(EventsMissing::Book(BookState::Pending));
            through_ms = None;
        }
        _ => {}
    }
    Known {
        open_ms: asked.span.time.start,
        prices: asked.span.prices.clone(),
        through_ms,
        book: Arc::new(pending(events)),
    }
}

#[cfg(test)]
#[path = "forming_events_tests.rs"]
mod tests;
