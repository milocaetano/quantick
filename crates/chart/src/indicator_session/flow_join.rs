//! The join of a pane's closed bars with their book facts, for scripts that
//! read `book`.
//!
//! Contract:
//! - The host runs every slot over the same bars in lockstep, so the join
//!   holds the whole pane: a command carrying closed bars waits for their
//!   facts, and every command after it waits behind it, in order (the
//!   protocol's own [`fold_parked`] folds what queues). Only while some slot
//!   reads `book` ([`BookJoin::Ask`]); otherwise nothing waits.
//! - Each held command asks once ([`BarBookAsk`]) on a channel of its own,
//!   which the tab hands to the book worker; the answer comes back on it,
//!   never through the worker's latest-wins mailbox, already read into the
//!   script's facts on that worker's thread ([`Reply`]).
//! - The book's record cannot tell a print the feed lost from a quiet market:
//!   a bar's events go only where the bar says its trade feed lost none
//!   ([`ScriptBook::check_trade_feed`]).
//! - A feed with no book ([`BookJoin::NoBook`]) reads `none` at once,
//!   without asking. A channel that closes unanswered, as when the book
//!   worker is gone, releases its bars at once as a `worker_down` gap.
//! - The forming bar never waits: it reads `pending`, with the newest events
//!   known where a slot reads them ([`FormingEvents`]).

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use quantick_indicators::FootprintBar;
use quantick_indicators::script_flow::{
    Book, BookDrop, BookEvent, BookEventKind, BookEvents, BookGap, BookLevel, BookSnapshot,
    BookState, DropEvidence, EventsMissing, GapReason, ScriptBook,
};
use quantick_orderflow::bar_book::{self as core, GapStream, MAX_BAR_LEVELS};
use quantick_orderflow::book_worker::{AskEvents, BarBookAnswer, BarBookAsk, BarSpan, Reply};
use quantick_orderflow::history::RestingSide;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::{IndicatorCommand, fold_parked};
use forming_events::FormingEvents;

mod forming_events;

/// Whether a pane's closed bars wait for their book facts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BookJoin {
    /// No slot reads `book`: nothing waits, nothing is given.
    #[default]
    Off,
    /// The feed has no book: every bar reads `none`, at once.
    NoBook,
    /// Ask the book worker and hold the pane until it answers.
    Ask,
    /// As [`Self::Ask`], and for the bars' events, which some slot reads.
    AskEvents,
}

impl BookJoin {
    fn asks(self) -> bool {
        matches!(self, Self::Ask | Self::AskEvents)
    }

    /// Whether a pane that joined under `was` must replay its bars: they
    /// were run without data a slot now reads.
    #[must_use]
    pub fn replays_after(self, was: Self) -> bool {
        (was == Self::Off && self != Self::Off) || (was == Self::Ask && self == Self::AskEvents)
    }
}

/// A command and, when it carries closed bars, their answer to come.
struct Held {
    command: IndicatorCommand,
    answer: Option<Receiver<Vec<Arc<ScriptBook>>>>,
}

/// One pane's join: what it holds, and the asks not yet sent.
pub struct FlowJoin {
    mode: BookJoin,
    held: VecDeque<Held>,
    asks: Vec<BarBookAsk>,
    /// A command that is no bar or preview queued behind a held bar: the
    /// trader's edit waits on a market that may stay quiet, so the held bars
    /// are answered now, not final.
    settle: bool,
    none: Arc<ScriptBook>,
    forming: FormingEvents,
}

impl Default for FlowJoin {
    fn default() -> Self {
        Self {
            mode: BookJoin::Off,
            held: VecDeque::new(),
            asks: Vec::new(),
            settle: false,
            none: Arc::new(ScriptBook::state_only(BookState::None, true)),
            forming: FormingEvents::default(),
        }
    }
}

impl FlowJoin {
    #[must_use]
    pub fn mode(&self) -> BookJoin {
        self.mode
    }

    /// Join under `mode` from now on; a hold it no longer needs is released
    /// at the next [`Self::release`].
    pub fn set_mode(&mut self, mode: BookJoin) {
        self.mode = mode;
    }

    /// The asks made since the last call, for the book worker.
    pub fn take_asks(&mut self) -> Vec<BarBookAsk> {
        std::mem::take(&mut self.asks)
    }

    /// Whether a command waits on held bars that must be answered now
    /// ([`Self::settle`]); asking clears it.
    pub fn take_settle(&mut self) -> bool {
        std::mem::take(&mut self.settle)
    }

    /// How many commands wait.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// `command` as it may go now, or `None` while it waits.
    pub fn admit(&mut self, mut command: IndicatorCommand) -> Option<IndicatorCommand> {
        match self.mode {
            BookJoin::Off => {}
            BookJoin::NoBook => {
                let none = &self.none;
                closed_bars(&mut command)
                    .iter_mut()
                    .for_each(|bar| bar.flow.book = Book::Given(Arc::clone(none)));
            }
            BookJoin::Ask | BookJoin::AskEvents => {
                let spans: Vec<BarSpan> = closed_bars(&mut command).iter().map(span).collect();
                if !spans.is_empty() {
                    let (reply, answer) = channel();
                    let asked = spans.clone();
                    let reply = Reply::new(move |answers| {
                        let books = (answers.zip(&asked))
                            .map(|(answer, span)| Arc::new(script_book(&answer, span)))
                            .collect();
                        // A pane that left wants no answer.
                        let _ = reply.send(books);
                    });
                    let settle = matches!(command, IndicatorCommand::BarClosed(_));
                    self.asks.push(BarBookAsk {
                        spans,
                        events: match self.mode {
                            BookJoin::AskEvents => AskEvents::Whole,
                            _ => AskEvents::No,
                        },
                        settle,
                        reply,
                    });
                    self.held.push_back(Held {
                        command,
                        answer: Some(answer),
                    });
                    return None;
                }
            }
        }
        if self.held.is_empty() {
            self.give_forming(&mut command);
            return Some(command);
        }
        self.settle |= !matches!(
            command,
            IndicatorCommand::PartialUpdated { .. } | IndicatorCommand::BarClosed(_)
        );
        let newer = match self.held.back_mut() {
            Some(Held {
                command: older,
                answer: None,
            }) => fold_parked(older, command),
            _ => Some(command),
        };
        if let Some(command) = newer {
            self.held.push_back(Held {
                command,
                answer: None,
            });
        }
        None
    }

    /// The next held command that may go now, its bars given their facts.
    pub fn release(&mut self) -> Option<IndicatorCommand> {
        let front = self.held.front()?;
        let answered = match &front.answer {
            None => Answered::Nothing,
            Some(answer) => match answer.try_recv() {
                Ok(books) => Answered::Facts(books),
                Err(TryRecvError::Disconnected) => Answered::Gone,
                Err(TryRecvError::Empty) if self.mode.asks() => return None,
                Err(TryRecvError::Empty) => Answered::Unasked,
            },
        };
        if front.answer.is_some() {
            // A closed bar goes: the next forming bar is another one, though
            // it may open in the same millisecond.
            self.forming = FormingEvents::default();
        }
        let mut command = self.held.pop_front()?.command;
        let bars = closed_bars(&mut command);
        match answered {
            Answered::Nothing => {}
            Answered::Facts(books) => {
                let mut books = books.into_iter();
                bars.iter_mut().for_each(|bar| give(bar, books.next()));
            }
            Answered::Gone => bars.iter_mut().for_each(|bar| give(bar, None)),
            // Asked of a book the feed no longer has: not known, never `none`.
            Answered::Unasked => {}
        }
        self.give_forming(&mut command);
        Some(command)
    }

    /// Give a forming bar about to go the newest events known, and ask for
    /// those since; only where a slot reads them.
    fn give_forming(&mut self, command: &mut IndicatorCommand) {
        if self.mode == BookJoin::AskEvents
            && let IndicatorCommand::PartialUpdated { partial: Some(bar) } = command
        {
            self.asks.extend(self.forming.give(bar));
        }
    }
}

enum Answered {
    /// The command carries no closed bar.
    Nothing,
    Facts(Vec<Arc<ScriptBook>>),
    /// The channel closed unanswered.
    Gone,
    /// No answer, and no slot waits for one any more.
    Unasked,
}

/// The closed bars `command` carries, oldest first.
fn closed_bars(command: &mut IndicatorCommand) -> &mut [FootprintBar] {
    match command {
        IndicatorCommand::BarClosed(bar) => std::slice::from_mut(bar),
        IndicatorCommand::Backfilled(bars) | IndicatorCommand::Rebuild(bars, _) => bars,
        _ => &mut [],
    }
}

/// A bar's span: its own prints' time, inclusive of the last, and its range.
fn span(bar: &FootprintBar) -> BarSpan {
    let bar = &bar.bar;
    BarSpan {
        time: bar.open_time..bar.close_time.saturating_add(1),
        prices: bar.low..=bar.high,
    }
}

/// Give a closed bar its facts; `None` where the worker had none for it.
fn give(bar: &mut FootprintBar, book: Option<Arc<ScriptBook>>) {
    let mut book = book.unwrap_or_else(|| {
        let time = span(bar).time;
        Arc::new(ScriptBook::worker_down(time.start, time.end))
    });
    if bar.flow.gap != Some(false) {
        Arc::make_mut(&mut book).check_trade_feed(bar.flow.gap);
    }
    bar.flow.book = Book::Given(book);
}

fn to_f64(value: Decimal) -> f64 {
    value.to_f64().unwrap_or(f64::NAN)
}

/// The script's facts from the worker's answer for the bar `span`. The book
/// at an instant its clock has not reached is not known: `null`, never the
/// empty book the read finds there.
pub(crate) fn script_book(answer: &BarBookAnswer, span: &BarSpan) -> ScriptBook {
    let prices = &span.prices;
    let reached = |at: i64| answer.book_clock_ms.is_some_and(|clock| clock >= at);
    let (open_known, close_known) = (reached(span.time.start), reached(span.time.end - 1));
    let book = &answer.book;
    let state = book_state(book.state);
    let snapshot = |levels: &Option<core::BookLevels>| {
        levels
            .as_ref()
            .map(|levels| snapshot(levels, book.levels_truncated, answer.bucket, prices))
    };
    let drops = book.drops.as_ref().map(|drops| {
        (drops.iter())
            .map(|drop| BookDrop {
                time_ms: drop.time_ms,
                price: to_f64(drop.price),
                bid: drop.side == RestingSide::Bid,
                before: to_f64(drop.before),
                after: to_f64(drop.after),
                evidence: match drop.evidence {
                    core::DropEvidence::DepthOnly => DropEvidence::DepthOnly,
                    core::DropEvidence::WithTrades => DropEvidence::WithTrades,
                    core::DropEvidence::Unknown => DropEvidence::Unknown,
                },
            })
            .collect()
    });
    ScriptBook {
        state,
        is_final: book.is_final,
        observed_at_ms: book.observed_at_ms,
        held_ms: book.held_ms,
        precision: matches!(state, BookState::Observed | BookState::Held)
            .then(|| to_f64(book.precision)),
        open: snapshot(&book.open).filter(|_| open_known),
        close: snapshot(&book.close).filter(|_| close_known),
        drops,
        events: script_events(answer, span),
        gaps: (book.gaps.iter()).map(gap).collect(),
        levels_truncated: book.levels_truncated,
        drops_truncated: book.drops_truncated,
    }
}

fn book_state(state: core::BookState) -> BookState {
    match state {
        core::BookState::Observed => BookState::Observed,
        core::BookState::Held => BookState::Held,
        core::BookState::Gap => BookState::Gap,
        core::BookState::Evicted => BookState::Evicted,
        core::BookState::Unrecorded => BookState::Unrecorded,
        core::BookState::None => BookState::None,
        core::BookState::Pending => BookState::Pending,
    }
}

/// The bar's events, or why the store has none.
fn script_events(answer: &BarBookAnswer, span: &BarSpan) -> Result<BookEvents, EventsMissing> {
    use core::BookState::{Held, Observed, Pending};
    let book = &answer.book;
    let Some(events) = &book.events else {
        let time = &span.time;
        let unprinted = (book.gaps.iter()).any(|gap| {
            gap.stream == GapStream::Prints
                && gap.from_ms < time.end
                && gap.to_ms.is_none_or(|to| to > time.start)
        });
        return Err(match book.state {
            Observed | Held | Pending if unprinted => EventsMissing::PrintsOff,
            Observed | Held => EventsMissing::Book(BookState::Pending),
            state => EventsMissing::Book(book_state(state)),
        });
    };
    let list = (events.entries.iter())
        .map(|event| BookEvent {
            time_ms: event.time_ms,
            price: to_f64(event.price),
            tied: event.tied,
            kind: match &event.kind {
                core::BarEventKind::Trade { id, quantity, side } => BookEventKind::Trade {
                    id: *id,
                    size: to_f64(*quantity),
                    side: *side,
                },
                core::BarEventKind::Depth { side, total } => BookEventKind::Depth {
                    bid: *side == RestingSide::Bid,
                    size: total.map(to_f64),
                },
            },
        })
        .collect();
    Ok(BookEvents {
        truncated: events.truncated,
        bucket: to_f64(answer.bucket),
        precision: to_f64(book.precision),
        list,
    })
}

/// One instant's levels, and the buckets they answer for: those of the
/// bar's range, narrowed past a side's farthest kept level when it was cut.
fn snapshot(
    levels: &core::BookLevels,
    truncated: bool,
    bucket: Decimal,
    prices: &RangeInclusive<Decimal>,
) -> BookSnapshot {
    let edge = |price: Decimal| {
        if bucket > Decimal::ZERO {
            (price / bucket).floor() * bucket
        } else {
            price
        }
    };
    let mut from = edge(*prices.start());
    let mut to = edge(*prices.end()) + bucket.max(Decimal::ZERO);
    if truncated && levels.bids.len() >= MAX_BAR_LEVELS {
        from = from.max(levels.bids.last().map_or(from, |level| level.price));
    }
    if truncated && levels.asks.len() >= MAX_BAR_LEVELS {
        to = to.min(levels.asks.last().map_or(to, |level| level.price + bucket));
    }
    let side = |levels: &[core::RestingLevel]| {
        (levels.iter())
            .map(|level| BookLevel {
                price: to_f64(level.price),
                size: to_f64(level.quantity),
            })
            .collect()
    };
    BookSnapshot {
        bids: side(&levels.bids),
        asks: side(&levels.asks),
        from: to_f64(from),
        to: to_f64(to),
        bucket: to_f64(bucket),
    }
}

/// A store gap with its raw reason read into the script's reason set.
fn gap(gap: &core::BarGap) -> BookGap {
    let reason = match (gap.stream, gap.reason.as_str()) {
        (GapStream::Prints, _) => GapReason::PrintsOff,
        (GapStream::Book, "snapshot_replaced") => GapReason::Snapshot,
        // A resync or a failure: the book lost updates.
        (GapStream::Book, reason)
            if reason.starts_with("snapshot")
                || matches!(
                    reason,
                    "sequence_gap" | "delta_rejected" | "orderbook_apply_error"
                ) =>
        {
            GapReason::LostEvent
        }
        // Capture stopped, the feed disconnected or restarted.
        (GapStream::Book, _) => GapReason::Disconnect,
    };
    BookGap {
        from_ms: gap.from_ms,
        to_ms: gap.to_ms,
        reason,
    }
}

#[cfg(test)]
#[path = "flow_join_tests.rs"]
mod tests;
