//! `data: ["book"]`: the book facts of the bar's time span, read from the
//! book's own history by event time.
//!
//! A script reads `book`, never `null`: its `state` says what data there is
//! and `final` whether it can still change. Values the state cannot give are
//! `null`, never 0, and `book.sizeAt` answers `null` outside the levels kept.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::{BarFlow, BookEvents, EventsMissing, Kind};

/// The most book facts a host keeps for the bars it replays into a script
/// added later. Past it the oldest read `evicted` until a rebuild reads them
/// again from the book: their events first, then the rest.
pub const MAX_KEPT_BOOK_BYTES: usize = 8 * 1024 * 1024;

pub(super) const KIND: Kind = Kind {
    name: "book",
    empty: |globals| write(&BarFlow::default(), globals),
    write,
    forget: Some(|flow| flow.book = Book::NotGiven),
};

fn write(flow: &BarFlow, globals: &mut Map<String, Value>) {
    let book = match &flow.book {
        Book::Given(book) => book.json(),
        Book::NotGiven => ScriptBook::state_only(BookState::Pending, false).json(),
        Book::Dropped => ScriptBook::state_only(BookState::Evicted, false).json(),
    };
    globals.insert("book".to_owned(), book);
}

/// A bar's book facts as the host holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Book {
    /// The facts did not reach this run, as on the forming bar: `pending`.
    #[default]
    NotGiven,
    /// The facts read for the bar, shared by every script.
    Given(Arc<ScriptBook>),
    /// Kept once, dropped under [`MAX_KEPT_BOOK_BYTES`]: `evicted`, not final.
    Dropped,
}

/// What book data there is for the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookState {
    Observed,
    Held,
    Gap,
    Evicted,
    Unrecorded,
    None,
    Pending,
}

impl BookState {
    /// The text `book.state` reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Held => "held",
            Self::Gap => "gap",
            Self::Evicted => "evicted",
            Self::Unrecorded => "unrecorded",
            Self::None => "none",
            Self::Pending => "pending",
        }
    }
}

/// What the tape says beside a drop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEvidence {
    DepthOnly,
    WithTrades,
    Unknown,
}

impl DropEvidence {
    fn as_str(self) -> &'static str {
        match self {
            Self::DepthOnly => "depth_only",
            Self::WithTrades => "with_trades",
            Self::Unknown => "unknown",
        }
    }
}

/// Why the bar's data has a hole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapReason {
    /// The book missed an update.
    LostEvent,
    /// The feed disconnected or capture stopped.
    Disconnect,
    /// A new snapshot replaced the book.
    Snapshot,
    /// The book's worker is gone.
    WorkerDown,
    /// Prints were not recorded.
    PrintsOff,
}

impl GapReason {
    /// The text a gap's `reason` reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LostEvent => "lost_event",
            Self::Disconnect => "disconnect",
            Self::Snapshot => "snapshot",
            Self::WorkerDown => "worker_down",
            Self::PrintsOff => "prints_off",
        }
    }
}

/// A hole touching the bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BookGap {
    pub from_ms: i64,
    /// `None` while it is still open.
    pub to_ms: Option<i64>,
    pub reason: GapReason,
}

/// One price bucket's resting size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BookLevel {
    /// The bucket's lower edge.
    pub price: f64,
    pub size: f64,
}

/// The book around the bar's range at one instant.
#[derive(Debug, Clone, PartialEq)]
pub struct BookSnapshot {
    /// Best (highest) first.
    pub bids: Vec<BookLevel>,
    /// Best (lowest) first.
    pub asks: Vec<BookLevel>,
    /// Every bucket whose lower edge lies in `[from, to)` is listed or holds
    /// nothing; outside it the size is not known.
    pub from: f64,
    pub to: f64,
    /// The width of one bucket: a size is known only over whole buckets.
    pub bucket: f64,
}

/// One fall in displayed depth inside the bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BookDrop {
    pub time_ms: i64,
    pub price: f64,
    /// `true` for the bid side.
    pub bid: bool,
    pub before: f64,
    pub after: f64,
    pub evidence: DropEvidence,
}

/// One bar's book facts, as a script reads them.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptBook {
    pub state: BookState,
    pub is_final: bool,
    pub observed_at_ms: Option<i64>,
    pub held_ms: Option<i64>,
    /// How far a size may be from the live book, as a fraction of the
    /// larger; `None` where no book answered.
    pub precision: Option<f64>,
    pub open: Option<BookSnapshot>,
    pub close: Option<BookSnapshot>,
    pub drops: Option<Vec<BookDrop>>,
    /// The bar's events, or why they are not known. Never read by a script
    /// that does not name `events`.
    pub events: Result<Arc<BookEvents>, EventsMissing>,
    pub gaps: Vec<BookGap>,
    pub levels_truncated: bool,
    pub drops_truncated: bool,
}

impl ScriptBook {
    /// Facts with a state and nothing else.
    #[must_use]
    pub fn state_only(state: BookState, is_final: bool) -> Self {
        Self {
            state,
            is_final,
            observed_at_ms: None,
            held_ms: None,
            precision: None,
            open: None,
            close: None,
            drops: None,
            events: Err(EventsMissing::Book(state)),
            gaps: Vec::new(),
            levels_truncated: false,
            drops_truncated: false,
        }
    }

    /// A bar whose book worker is gone: a gap over the whole bar, not final,
    /// since a rebuild reads it again.
    #[must_use]
    pub fn worker_down(open_ms: i64, close_ms: i64) -> Self {
        Self {
            gaps: vec![BookGap {
                from_ms: open_ms,
                to_ms: Some(close_ms),
                reason: GapReason::WorkerDown,
            }],
            ..Self::state_only(BookState::Gap, false)
        }
    }

    /// Say what the trade feed knows of the bar ([`BarFlow::gap`]): the book's
    /// own record cannot tell a lost print from a quiet market, so its events
    /// stand only where the feed lost none.
    pub fn check_trade_feed(&mut self, gap: Option<bool>) {
        match gap {
            Some(false) => {}
            Some(true) => self.events = Err(EventsMissing::TradesLost),
            None => match self.events {
                Ok(_) | Err(EventsMissing::Book(BookState::Pending)) => {
                    self.events = Err(EventsMissing::TradesUnknown);
                }
                // The book's own reason is a known fact.
                Err(_) => {}
            },
        }
    }

    /// About how many bytes the host keeps for it.
    pub(super) fn bytes(&self) -> usize {
        let levels = |snapshot: &Option<BookSnapshot>| {
            snapshot
                .as_ref()
                .map_or(0, |at| at.bids.len() + at.asks.len())
        };
        let drops = self.drops.as_ref().map_or(0, Vec::len);
        std::mem::size_of::<Self>()
            + (levels(&self.open) + levels(&self.close)) * std::mem::size_of::<BookLevel>()
            + drops * std::mem::size_of::<BookDrop>()
            + self.events.as_ref().map_or(0, |events| events.bytes())
            + self.gaps.len() * std::mem::size_of::<BookGap>()
    }

    fn json(&self) -> Value {
        let time = |at: i64| at as f64;
        let snapshot = |at: &Option<BookSnapshot>| {
            at.as_ref().map_or(Value::Null, |at| {
                let levels = |levels: &[BookLevel]| {
                    (levels.iter())
                        .map(|level| json!({ "price": level.price, "size": level.size }))
                        .collect::<Vec<_>>()
                };
                json!({ "bids": levels(&at.bids), "asks": levels(&at.asks), "from": at.from, "to": at.to, "bucket": at.bucket })
            })
        };
        let drops = self.drops.as_ref().map_or(Value::Null, |drops| {
            (drops.iter())
                .map(|drop| {
                    json!({
                        "time": time(drop.time_ms),
                        "price": drop.price,
                        "side": if drop.bid { "bid" } else { "ask" },
                        "before": drop.before,
                        "after": drop.after,
                        "evidence": drop.evidence.as_str(),
                    })
                })
                .collect()
        });
        let gaps: Vec<Value> = (self.gaps.iter())
            .map(|gap| {
                json!({ "from": time(gap.from_ms), "to": gap.to_ms.map(time), "reason": gap.reason.as_str() })
            })
            .collect();
        json!({
            "state": self.state.as_str(),
            "final": self.is_final,
            "observedAt": self.observed_at_ms.map(time),
            "heldMs": self.held_ms.map(time),
            "precision": self.precision,
            "open": snapshot(&self.open),
            "close": snapshot(&self.close),
            "drops": drops,
            "gaps": gaps,
            "levelsTruncated": self.levels_truncated,
            "dropsTruncated": self.drops_truncated,
            // `events` fills both for a script that names that kind.
            "events": Value::Null,
            "eventsMissing": "not_named",
        })
    }
}

/// The book facts a host keeps under [`MAX_KEPT_BOOK_BYTES`]: a running sum,
/// so a bar costs the same however long the session. The oldest events go
/// first, and a whole book only once no events are left: it is dropped when it
/// would be without them, whatever another script names.
#[derive(Debug, Default)]
pub(crate) struct KeptBooks {
    bytes: usize,
    /// Every bar before it holds no events.
    events_from: usize,
    /// Every bar before it holds no facts.
    from: usize,
}

impl KeptBooks {
    /// Count the newest of `bars`, then drop the oldest past the cap.
    pub(crate) fn keep_newest(&mut self, bars: &mut [impl AsMut<Book>]) {
        if let Some(Book::Given(book)) = bars.last_mut().map(AsMut::as_mut) {
            self.bytes += book.bytes();
        }
        self.trim(bars);
    }

    /// Count all of `bars` afresh, then drop the oldest past the cap.
    pub(crate) fn keep_all(&mut self, bars: &mut [impl AsMut<Book>]) {
        *self = Self::default();
        for bar in bars.iter_mut() {
            if let Book::Given(book) = bar.as_mut() {
                self.bytes += book.bytes();
            }
        }
        self.trim(bars);
    }

    fn trim(&mut self, bars: &mut [impl AsMut<Book>]) {
        while self.bytes > MAX_KEPT_BOOK_BYTES && self.events_from < bars.len() {
            if let Book::Given(book) = bars[self.events_from].as_mut()
                && let Ok(events) = &book.events
            {
                self.bytes = self.bytes.saturating_sub(events.bytes());
                Arc::make_mut(book).events = Err(EventsMissing::Book(BookState::Evicted));
            }
            self.events_from += 1;
        }
        while self.bytes > MAX_KEPT_BOOK_BYTES && self.from < bars.len() {
            let book = bars[self.from].as_mut();
            if let Book::Given(given) = book {
                self.bytes = self.bytes.saturating_sub(given.bytes());
                *book = Book::Dropped;
            }
            self.from += 1;
        }
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
