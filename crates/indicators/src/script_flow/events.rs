//! `data: ["events"]`: the bar's trades and recorded depth changes one by
//! one, as `book.events`. Naming it names `book` too.
//!
//! The list is in the store's own order: by time, never market order
//! (`quantick_orderflow_core::bar_book`). `book.events` is `null` where either
//! stream was not recorded for the whole bar; `book.eventsMissing` says why.

use std::sync::Arc;

use quantick_engine::Side;
use serde_json::{Map, Value, json};

use super::{BarFlow, Book, BookState, Kind};

pub(super) const KIND: Kind = Kind {
    name: "events",
    // Its one value is a field of `book`, which the kind `book` defines.
    empty: |_| {},
    write,
    forget: Some(|flow| {
        if let Book::Given(book) = &mut flow.book
            && book.events.is_ok()
        {
            Arc::make_mut(book).events = Err(EventsMissing::Book(BookState::Pending));
        }
    }),
};

fn write(flow: &BarFlow, globals: &mut Map<String, Value>) {
    let Some(Value::Object(book)) = globals.get_mut("book") else {
        return;
    };
    let events = match &flow.book {
        Book::Given(given) => given.events.as_ref().map_err(|missing| *missing),
        Book::NotGiven => Err(EventsMissing::Book(BookState::Pending)),
        Book::Dropped => Err(EventsMissing::Book(BookState::Evicted)),
    };
    let (events, missing) = match events {
        Ok(events) => (events.json(), Value::Null),
        Err(missing) => (Value::Null, Value::from(missing.as_str())),
    };
    book.insert("events".to_owned(), events);
    book.insert("eventsMissing".to_owned(), missing);
}

/// Why a bar has no list of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventsMissing {
    /// The trade feed lost data in the time the bar answers for.
    TradesLost,
    /// The bar is older than the feed gaps still remembered: whether trades
    /// were lost in it is not known.
    TradesUnknown,
    /// Prints were not recorded for the whole bar.
    PrintsOff,
    /// The book has no whole record of the bar, for its own reason;
    /// [`BookState::Pending`] where it has not reached the bar's end yet.
    Book(BookState),
}

impl EventsMissing {
    /// The text `book.eventsMissing` reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TradesLost => "trades_lost",
            Self::TradesUnknown => "trades_unknown",
            Self::PrintsOff => "prints_off",
            Self::Book(state) => state.as_str(),
        }
    }
}

/// How many events earn a call one bar's budget more.
const EVENTS_PER_BUDGET: usize = 1_024;

/// How many bars' budget a call earns for the events in `bars`, its bars'
/// globals: reading and walking a full list costs more than one bar's worth,
/// and a busy bar must not stop the script. Without events it earns none.
pub(crate) fn budget(bars: &[Value]) -> u64 {
    let events: usize = (bars.iter())
        .filter_map(|globals| globals["book"]["events"]["rows"].as_array())
        .map(|rows| rows.len() / ROW)
        .sum();
    events.div_ceil(EVENTS_PER_BUDGET) as u64
}

/// One bar's events, by time.
#[derive(Debug, Clone, PartialEq)]
pub struct BookEvents {
    /// The bar held more events than the list keeps.
    pub truncated: bool,
    /// The width of one depth bucket.
    pub bucket: f64,
    /// How far a bucket's size moves before a change is recorded, as a
    /// fraction of the larger.
    pub precision: f64,
    pub list: Vec<BookEvent>,
}

/// One trade, or one bucket's new size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookEvent {
    pub time_ms: i64,
    /// The trade's price, or the bucket's lower edge.
    pub price: f64,
    /// The other stream has an event in the same millisecond.
    pub tied: bool,
    pub kind: BookEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BookEventKind {
    Trade {
        id: u64,
        size: f64,
        side: Side,
    },
    Depth {
        bid: bool,
        /// `None` where the bucket left a limited ladder's view.
        size: Option<f64>,
    },
}

impl BookEvents {
    /// How many bytes the list takes.
    pub(super) fn bytes(&self) -> usize {
        self.list.len() * std::mem::size_of::<BookEvent>()
    }

    /// The list crosses as one flat run of numbers, [`ROW`] an event, which
    /// the prelude reads into the records `quantick.d.ts` names: a full bar
    /// sent as records took about twice as long.
    fn json(&self) -> Value {
        let rows: Vec<Value> = self.list.iter().flat_map(BookEvent::row).collect();
        json!({
            "truncated": self.truncated,
            "bucket": self.bucket,
            "precision": self.precision,
            "rows": rows,
        })
    }
}

/// How many numbers one event crosses as.
const ROW: usize = 6;

impl BookEvent {
    /// Time, side, price, size, id and whether it is tied, the side an index
    /// into the prelude's `__EVENT_SIDES`; `null` is a size not known.
    fn row(&self) -> [Value; ROW] {
        let (side, size, id) = match self.kind {
            BookEventKind::Trade { id, size, side } => {
                (u8::from(side == Side::Sell), Some(size), Some(id))
            }
            BookEventKind::Depth { bid, size } => (if bid { 2 } else { 3 }, size, None),
        };
        [
            // Exact for any epoch millisecond below 2^53.
            Value::from(self.time_ms as f64),
            Value::from(side),
            Value::from(self.price),
            Value::from(size),
            Value::from(id),
            Value::from(u8::from(self.tied)),
        ]
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
