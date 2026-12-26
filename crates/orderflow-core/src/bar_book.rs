//! [`bar_book`]: the book facts of one bar's time span `[open, close)`, read
//! through [`FlowRead`] by event time.
//!
//! Contract:
//! - A pure function of what the store holds for the span, never of what a
//!   channel has applied so far: two stores holding the same events give the
//!   same answer, whatever order the two streams arrived in.
//! - [`BarBook::is_final`] only once [`FlowReadMeta::complete_through_ms`]
//!   has passed the close plus [`FlowReadMeta::correlation_ms`]: until then
//!   a book update or a late print within that window may still change it.
//! - Unknown is never zero: a span the store cannot answer has a state and
//!   no values, and a drop near prints that were not recorded has
//!   [`DropEvidence::Unknown`].
//! - Bounded: levels per side, drops and events per bar are capped, each cut
//!   flagged.

use std::ops::{ControlFlow, Range, RangeInclusive};

use rust_decimal::Decimal;

use crate::flow_read::{FlowRead, FlowReadEnd, FlowReadMeta, FlowWindow, MAX_FLOW_ITEMS, Visit};
use crate::history::{BboStep, CoverageGap, DEPTH_PRECISION, LiquidityRun, PrintGap, RestingSide};
use crate::interaction::{LiquidityEvent, LiquidityEvidence};

mod events;

pub use events::{BarEvent, BarEventKind, BarEvents, MAX_BAR_EVENTS};

/// Most levels kept per side at the open and at the close.
pub const MAX_BAR_LEVELS: usize = 32;
/// Most depth drops kept per bar.
pub const MAX_BAR_DROPS: usize = 512;

/// The caps of one [`bar_book`] read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarBookCaps {
    /// Levels kept per side, nearest the touch first.
    pub levels_per_side: usize,
    /// Drops kept, first by time.
    pub drops: usize,
    /// Events kept, first by time; `None` reads none and costs nothing.
    pub events: Option<usize>,
}

impl Default for BarBookCaps {
    fn default() -> Self {
        Self {
            levels_per_side: MAX_BAR_LEVELS,
            drops: MAX_BAR_DROPS,
            events: None,
        }
    }
}

/// What book data there is for the span; [`BarBook::is_final`] says
/// separately whether it can still change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookState {
    /// Synced, and the span's book changed inside the bar, with no gap.
    Observed,
    /// Synced, but the span's book did not change inside the bar: its values
    /// are the book as of [`BarBook::observed_at_ms`], before the open.
    Held,
    /// The book lost coverage inside the bar; [`BarBook::gaps`] says why.
    Gap,
    /// Recorded once, but retention or a cap has removed it.
    Evicted,
    /// Before the store's book began: nothing was recorded at the open.
    Unrecorded,
    /// The feed has no book ([`BarBook::none`]); no store answers it.
    None,
    /// The forming bar ([`BarBook::pending`]); no store answers it.
    Pending,
}

/// One price bucket's resting quantity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestingLevel {
    /// The bucket's inclusive lower edge.
    pub price: Decimal,
    pub quantity: Decimal,
}

/// The book inside the price span at one instant: bids best (highest)
/// first, asks best (lowest) first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BookLevels {
    pub bids: Vec<RestingLevel>,
    pub asks: Vec<RestingLevel>,
}

/// What the tape says beside a drop: never a cause, never "cancel" or "fill".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEvidence {
    /// No compatible print was recorded near it.
    DepthOnly,
    /// Compatible prints were recorded near it.
    WithTrades,
    /// Prints near it were not recorded: either label could be true.
    Unknown,
}

/// One fall in displayed depth inside the bar, at a base price bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookDrop {
    pub time_ms: i64,
    /// The bucket's inclusive lower edge.
    pub price: Decimal,
    pub side: RestingSide,
    pub before: Decimal,
    pub after: Decimal,
    pub evidence: DropEvidence,
}

/// Which recorded stream a [`BarGap`] interrupted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GapStream {
    Book,
    Prints,
}

/// A coverage gap touching the bar, with the store's own reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarGap {
    pub from_ms: i64,
    /// `None` while the gap is still open.
    pub to_ms: Option<i64>,
    pub stream: GapStream,
    pub reason: String,
}

/// The book facts of one bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarBook {
    pub state: BookState,
    /// Whether the facts can no longer change; see the module contract.
    pub is_final: bool,
    /// Observed: the latest change of the span's book inside the bar. Held:
    /// the latest change of the span or the top at or before the open.
    pub observed_at_ms: Option<i64>,
    /// Held: how long before the close [`Self::observed_at_ms`] lies.
    pub held_ms: Option<i64>,
    /// [`FlowReadMeta::depth_precision`]: how far a quantity may be from the
    /// live book, as a fraction of the larger.
    pub precision: Decimal,
    /// The span's book at the open; `None` unless observed or held.
    pub open: Option<BookLevels>,
    /// The span's book at the bar's last instant; `None` unless observed or
    /// held.
    pub close: Option<BookLevels>,
    /// The span's drops in time order; `None` unless observed or held.
    pub drops: Option<Vec<BookDrop>>,
    /// The span's prints and depth changes one by one. `None` unless
    /// [`BarBookCaps::events`] asked for them and both streams were recorded
    /// for the whole bar: a print gap or a clock short of the close says why.
    pub events: Option<BarEvents>,
    /// Book gaps touching the bar, and print gaps within the correlation
    /// window of it, ordered by start.
    pub gaps: Vec<BarGap>,
    /// Some side at the open or the close held more levels than the cap.
    pub levels_truncated: bool,
    /// The span held more drops than the cap.
    pub drops_truncated: bool,
}

impl BarBook {
    fn state_only(state: BookState, is_final: bool, precision: Decimal) -> Self {
        Self {
            state,
            is_final,
            observed_at_ms: None,
            held_ms: None,
            precision,
            open: None,
            close: None,
            drops: None,
            events: None,
            gaps: Vec::new(),
            levels_truncated: false,
            drops_truncated: false,
        }
    }

    /// A feed with no book: final, it never gains one.
    #[must_use]
    pub fn none() -> Self {
        Self::state_only(BookState::None, true, DEPTH_PRECISION)
    }

    /// The forming bar: never final, it is answered at its close.
    #[must_use]
    pub fn pending() -> Self {
        Self::state_only(BookState::Pending, false, DEPTH_PRECISION)
    }
}

/// The book facts of the bar `time` (`[open, close)`, at least 1 ms) over
/// the price buckets intersecting `prices`.
#[must_use]
pub fn bar_book(
    read: &dyn FlowRead,
    time: Range<i64>,
    prices: RangeInclusive<Decimal>,
    caps: BarBookCaps,
) -> BarBook {
    let meta = read.meta();
    let open = time.start;
    let close = time.end.max(open.saturating_add(1));
    let Covered {
        is_final,
        gaps,
        print_gaps,
        unrecorded_before,
    } = match covered(read, &meta, open, close) {
        Ok(covered) => covered,
        Err(unknown) => return *unknown,
    };
    let reach = meta.correlation_ms.max(0);
    let events = (caps.events)
        .filter(|_| {
            let known = |through| through >= close - 1;
            meta.complete_through_ms.is_some_and(known) && !lost_prints(&print_gaps, &(open..close))
        })
        .map(|cap| events::events(read, open, open..close, &prices, cap));
    let span = Span::new(&meta, prices);

    // A run still open ends, for the read, at the book's latest instant, so a
    // window starting at or after it misses the book in force. The streams'
    // clock is at or before that instant: start just under it.
    let from_ms = meta
        .complete_through_ms
        .map_or(open, |through| open.min(through.saturating_sub(1)));
    let resting = resting(read, from_ms..close, open, &span, caps.levels_per_side);
    let (drops, drops_truncated) = drops(read, open, close, &span, caps.drops, |time_ms| {
        time_ms.saturating_sub(reach) < unrecorded_before
            || print_gaps.iter().any(|gap| {
                gap.from_ms <= time_ms.saturating_add(reach)
                    && gap
                        .to_ms
                        .is_none_or(|to| to > time_ms.saturating_sub(reach))
            })
    });
    let changed_at = resting
        .changed_at
        .max(drops.iter().map(|drop| drop.time_ms).max());
    let (state, observed_at_ms, held_ms) = match changed_at {
        Some(at) => (BookState::Observed, Some(at), None),
        None => {
            // Retention moves a standing run's start up to its floor: a start
            // at or before the floor says only "at or before", so none.
            let held_at = resting.held_at.max(top_start_at(read, open)).filter(|at| {
                meta.retained_from_ms
                    .zip(meta.book_recorded_from_ms)
                    .is_none_or(|(floor, began)| floor <= began || *at > floor)
            });
            (BookState::Held, held_at, held_at.map(|at| close - at))
        }
    };
    BarBook {
        state,
        is_final,
        observed_at_ms,
        held_ms,
        precision: meta.depth_precision,
        open: Some(resting.open),
        close: Some(resting.close),
        drops: Some(drops),
        events,
        gaps,
        levels_truncated: resting.levels_truncated,
        drops_truncated,
    }
}

/// The forming bar `time`, whose end is the newest print it holds: its events
/// from `from_ms` on, at most `cap`, as far as both streams have arrived
/// ([`BarEvents::through_ms`]). Never final. [`BookState::Pending`], or why
/// the store cannot answer the bar at all.
#[must_use]
pub fn forming_book(
    read: &dyn FlowRead,
    time: Range<i64>,
    from_ms: i64,
    prices: &RangeInclusive<Decimal>,
    cap: usize,
) -> BarBook {
    let meta = read.meta();
    let covered = match covered(read, &meta, time.start, time.end) {
        Ok(covered) => covered,
        Err(unknown) => {
            return BarBook {
                is_final: false,
                ..*unknown
            };
        }
    };
    let arrived = (meta.complete_through_ms).map_or(i64::MIN, |through| through.saturating_add(1));
    let until = time.end.min(arrived);
    let events = (from_ms < until && !lost_prints(&covered.print_gaps, &(time.start..until)))
        .then(|| events::events(read, time.start, from_ms..until, prices, cap));
    BarBook {
        events,
        gaps: covered.gaps,
        ..BarBook::state_only(BookState::Pending, false, meta.depth_precision)
    }
}

/// What the store says of a bar whose book it holds whole.
struct Covered {
    is_final: bool,
    /// [`BarBook::gaps`].
    gaps: Vec<BarGap>,
    /// The print gaps within the correlation window of the bar.
    print_gaps: Vec<BarGap>,
    /// Prints before it were not recorded, or are gone.
    unrecorded_before: i64,
}

/// Whether the book of `[open, close)` was recorded and is kept whole; `Err`
/// is the answer of a bar it was not.
fn covered(
    read: &dyn FlowRead,
    meta: &FlowReadMeta,
    open: i64,
    close: i64,
) -> Result<Covered, Box<BarBook>> {
    let state_only = |state, is_final| BarBook::state_only(state, is_final, meta.depth_precision);
    match meta.book_recorded_from_ms {
        // Book timestamps never go back: once the book began, nothing
        // before it can be recorded.
        Some(began) if open < began => return Err(state_only(BookState::Unrecorded, true).into()),
        None => return Err(state_only(BookState::Unrecorded, false).into()),
        Some(_) => {}
    }
    // A drop's label reads the prints within the correlation window of it,
    // so a bar whose window reaches below a floor retention moved has lost
    // what labels it. Below the floor where recording began, those prints
    // were never recorded: the bar is answered, such drops read unknown.
    let reach = meta.correlation_ms.max(0);
    let began = meta.book_recorded_from_ms.unwrap_or(i64::MIN);
    let floor = [meta.retained_from_ms, meta.reductions_from_ms]
        .into_iter()
        .flatten()
        .max();
    if floor.is_some_and(|floor| open < floor || (floor > began && open - reach < floor)) {
        return Err(state_only(BookState::Evicted, true).into());
    }
    let is_final = meta
        .complete_through_ms
        .is_some_and(|through| through >= close.saturating_add(reach));
    let book_gaps = book_gaps(read, open, close);
    let print_gaps = print_gaps(
        read,
        open.saturating_sub(reach),
        close.saturating_add(reach),
    );
    let mut gaps: Vec<_> = book_gaps.iter().chain(&print_gaps).cloned().collect();
    gaps.sort_by_key(|gap| (gap.from_ms, gap.stream, gap.to_ms));
    if !book_gaps.is_empty() {
        return Err(Box::new(BarBook {
            gaps,
            ..state_only(BookState::Gap, is_final)
        }));
    }
    Ok(Covered {
        is_final,
        gaps,
        print_gaps,
        unrecorded_before: floor.unwrap_or(i64::MIN),
    })
}

/// Whether `gaps` say that some print of `time` was not recorded.
#[must_use]
pub fn lost_prints(gaps: &[BarGap], time: &Range<i64>) -> bool {
    (gaps.iter().filter(|gap| gap.stream == GapStream::Prints))
        .any(|gap| gap.from_ms < time.end && gap.to_ms.is_none_or(|to| to > time.start))
}

/// The base buckets a price range covers.
struct Span {
    low: Decimal,
    high: Decimal,
    bucket: Decimal,
}

impl Span {
    fn new(meta: &FlowReadMeta, prices: RangeInclusive<Decimal>) -> Self {
        let (low, high) = prices.into_inner();
        Self {
            low,
            high,
            bucket: meta.base_grouping,
        }
    }

    /// Whether the bucket with lower edge `price` intersects the range.
    fn holds(&self, price: Decimal) -> bool {
        price <= self.high && price + self.bucket > self.low
    }
}

/// Every item of `[from_ms, until_ms)`, page after page, until the read
/// ends or `visit` stops it.
fn read_all<T>(
    from_ms: i64,
    until_ms: i64,
    mut read: impl FnMut(FlowWindow, &mut Visit<'_, T>) -> FlowReadEnd,
    visit: &mut Visit<'_, T>,
) -> FlowReadEnd {
    let mut window = FlowWindow {
        from_ms,
        until_ms,
        max_items: MAX_FLOW_ITEMS,
        skip: 0,
    };
    loop {
        match read(window, visit) {
            FlowReadEnd::Truncated {
                resume_from_ms,
                skip,
            } => {
                window = FlowWindow {
                    from_ms: resume_from_ms,
                    skip,
                    ..window
                };
            }
            end => return end,
        }
    }
}

fn book_gaps(read: &dyn FlowRead, from_ms: i64, until_ms: i64) -> Vec<BarGap> {
    let mut gaps = Vec::new();
    read_all(
        from_ms,
        until_ms,
        |window, visit| read.gaps(window, visit),
        &mut |gap: &CoverageGap| {
            gaps.push(BarGap {
                from_ms: gap.start_ms,
                to_ms: gap.end_ms,
                stream: GapStream::Book,
                reason: gap.reason.clone(),
            });
            ControlFlow::Continue(())
        },
    );
    gaps
}

fn print_gaps(read: &dyn FlowRead, from_ms: i64, until_ms: i64) -> Vec<BarGap> {
    let mut gaps = Vec::new();
    read_all(
        from_ms,
        until_ms,
        |window, visit| read.print_gaps(window, visit),
        &mut |gap: &PrintGap| {
            gaps.push(BarGap {
                from_ms: gap.start_ms,
                to_ms: gap.end_ms,
                stream: GapStream::Prints,
                reason: gap.reason.clone(),
            });
            ControlFlow::Continue(())
        },
    );
    gaps
}

/// The span's book at the open and the close, from one pass over its runs.
struct Resting {
    open: BookLevels,
    close: BookLevels,
    levels_truncated: bool,
    /// The latest start or end of a span run inside the bar.
    changed_at: Option<i64>,
    /// The latest start among the span runs in force at the open.
    held_at: Option<i64>,
}

/// The runs are read over `window`, which starts at or before `open`.
fn resting(read: &dyn FlowRead, window: Range<i64>, open: i64, span: &Span, cap: usize) -> Resting {
    let close = window.end;
    let last = close - 1;
    let in_force =
        |run: &LiquidityRun, at: i64| run.start_ms <= at && run.end_ms.is_none_or(|end| end > at);
    let (mut at_open, mut at_close) = (BookLevels::default(), BookLevels::default());
    let (mut changed_at, mut held_at) = (None::<i64>, None::<i64>);
    read_all(
        window.start,
        close,
        |window, visit| read.resting(window, visit),
        &mut |run: &LiquidityRun| {
            if !span.holds(run.price_bucket) {
                return ControlFlow::Continue(());
            }
            let level = || RestingLevel {
                price: run.price_bucket,
                quantity: run.quantity,
            };
            if in_force(run, open) {
                side_of(&mut at_open, run.side).push(level());
                held_at = held_at.max(Some(run.start_ms));
            }
            if in_force(run, last) {
                side_of(&mut at_close, run.side).push(level());
            }
            let ended_inside = run.end_ms.filter(|end| (open + 1..close).contains(end));
            let started_inside = Some(run.start_ms).filter(|start| (open..close).contains(start));
            changed_at = changed_at.max(ended_inside).max(started_inside);
            ControlFlow::Continue(())
        },
    );
    let open_cut = nearest_touch(&mut at_open, cap);
    let close_cut = nearest_touch(&mut at_close, cap);
    Resting {
        open: at_open,
        close: at_close,
        levels_truncated: open_cut || close_cut,
        changed_at,
        held_at,
    }
}

fn side_of(levels: &mut BookLevels, side: RestingSide) -> &mut Vec<RestingLevel> {
    match side {
        RestingSide::Bid => &mut levels.bids,
        RestingSide::Ask => &mut levels.asks,
    }
}

/// Order each side best first and keep `cap` of it; whether either was cut.
fn nearest_touch(levels: &mut BookLevels, cap: usize) -> bool {
    levels
        .bids
        .sort_by_key(|level| std::cmp::Reverse(level.price));
    levels.asks.sort_by_key(|level| level.price);
    let cut = levels.bids.len() > cap || levels.asks.len() > cap;
    levels.bids.truncate(cap);
    levels.asks.truncate(cap);
    cut
}

/// When the top of the book in force at `at_ms` began.
fn top_start_at(read: &dyn FlowRead, at_ms: i64) -> Option<i64> {
    let mut start = None;
    read_all(
        at_ms,
        at_ms.saturating_add(1),
        |window, visit| read.bbo_steps(window, visit),
        &mut |step: &BboStep| {
            start = start.max(Some(step.start_ms).filter(|start| *start <= at_ms));
            ControlFlow::Continue(())
        },
    );
    start
}

/// The span's first `cap` drops by time, and whether more were left;
/// `unwatched` tells an instant whose prints near it were not recorded.
fn drops(
    read: &dyn FlowRead,
    open: i64,
    close: i64,
    span: &Span,
    cap: usize,
    unwatched: impl Fn(i64) -> bool,
) -> (Vec<BookDrop>, bool) {
    let mut drops = Vec::new();
    let mut truncated = false;
    read_all(
        open,
        close,
        |window, visit| read.reductions(window, 1, visit),
        &mut |event: &LiquidityEvent| {
            if !span.holds(event.price_bucket) {
                return ControlFlow::Continue(());
            }
            if drops.len() == cap {
                truncated = true;
                return ControlFlow::Break(());
            }
            let evidence = if unwatched(event.timestamp_ms) {
                DropEvidence::Unknown
            } else {
                match event.evidence {
                    LiquidityEvidence::AggressionAligned => DropEvidence::WithTrades,
                    LiquidityEvidence::DepthOnly => DropEvidence::DepthOnly,
                }
            };
            drops.push(BookDrop {
                time_ms: event.timestamp_ms,
                price: event.price_bucket,
                side: event.side,
                before: event.before,
                after: event.after,
                evidence,
            });
            ControlFlow::Continue(())
        },
    );
    (drops, truncated)
}

#[cfg(test)]
#[path = "bar_book_tests.rs"]
mod bar_book_tests;
