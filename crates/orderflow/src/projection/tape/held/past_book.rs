//! The book beside a held tape, continued from its last read the way the
//! held tape's marks continue their last fold (`past_fold.rs`): the sweep of
//! the recorded runs goes on from where the last read stopped
//! ([`sweep_resumable`]), and the bands of runs that ended before then are
//! copied, coloured, instead of being cut and coloured again.
//!
//! Contract: a continued book equals a read from scratch, band for band and
//! gap for gap. A band that ended before the last read's cut reads only base
//! runs no later book can change, the fixed price rows and fraction of the
//! blocks, and the heat scale in force when it began, which no later scale
//! replaces but a truncation of the history can: every instant up to
//! [`LiquidityHistory::truncated_through_ms`] then reads the scale in force
//! there, so a copied band dated before it is coloured again. The cell
//! cap ranks every band again on each read, and gaps
//! and best-price lines are read again in full. Anything that could change a
//! copied band's place or size — other blocks, axis, grouping or lead,
//! settings, a snapshot or gap, a reset, retention moving the window's start
//! or a truncation after it, a book coloured without a scale — reads the
//! whole book again.

use std::cmp::Ordering;
use std::sync::{Arc, Weak};
use std::time::Instant;

use rust_decimal::Decimal;

use crate::LiquidityHistory;
use crate::cache_epoch::CacheEpoch;
use crate::config::HeatmapConfig;
use crate::grouping::{EffectiveGrouping, GroupingWindow, SweepCut, side_key, sweep_resumable};
use crate::projection::PastTape;
use crate::projection::heat_cells::{
    DraftCell, HeatKey, PriceRows, book_gaps, coloured, finish_coloured, held_cap_key, rank_held,
    recolour,
};
use crate::projection::model::{BOOK_BEYOND_LEAD, HISTORY_EVICTED, HeatmapCell, PriceWindow};
use crate::projection::past_heat::{PastHeat, reason_gap};
use crate::rebuild_cause::{TapeFold, TapeRefold};

/// What a held tape's book was read from, kept beside it so the next read
/// goes on from there.
#[derive(Debug)]
pub(crate) struct PastBook {
    /// The book this describes; weak, as [`crate::projection::PastFold`]'s tape.
    of: Weak<PastHeat>,
    /// The history's epoch and settings it was read under.
    epoch: CacheEpoch,
    /// Where the sweep's window began: the blocks' start, or retention's.
    start_ms: i64,
    /// Its bands were coloured on a measured or pinned heat scale.
    scaled: bool,
    /// The history's truncation when it was read: a later one colours the
    /// bands dated before it again.
    truncated_ms: Option<i64>,
    sweep: SweepCut,
    /// Where a read bounded to pieces stopped, as if the recorded book ended
    /// there; `None` when it read the whole blocks.
    through_ms: Option<i64>,
    /// The coloured bands of every run that ended before the cut: inside
    /// the blocks, and in their insets in the order a read cuts them.
    blocks: Inside,
    beside: Vec<Settled>,
}

/// The settled bands inside the blocks, in the order the next read needs:
/// the order a read cuts them while all fit the cell cap, else the cap's.
#[derive(Debug, Default)]
struct Inside {
    settled: Vec<Settled>,
    ranked: bool,
    /// The buffer the next read merges into, so a read allocates nothing
    /// for the bands it keeps.
    spare: Vec<Settled>,
}

/// A band of a run that ended before a read's cut, where a read puts it,
/// and what it is coloured by: when it is dated and its largest base level.
#[derive(Debug)]
struct Settled {
    order: Order,
    cell: HeatmapCell,
    at_ms: i64,
    peak: Decimal,
}

impl Settled {
    fn coloured(order: Order, draft: DraftCell, key: HeatKey<'_>, config: &HeatmapConfig) -> Self {
        let (at_ms, peak) = (draft.at_ms, draft.peak);
        let cell = coloured(draft, key, config);
        Self {
            order,
            cell,
            at_ms,
            peak,
        }
    }
}

/// The run's order ([`crate::grouping::sweep_grouped_runs`]), then which of
/// its pieces: before, inside or after the blocks.
type Order = (i64, i64, u64, u8, Decimal, u8);

/// What a read of the held book did, and what it cost.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeldBook {
    pub(crate) outcome: TapeFold,
    /// By the caller's clock, in microseconds; zero without one.
    pub(crate) cost_us: u64,
}

/// The held book's reads for one request: the last read, to go on from, and
/// the caller's clock.
pub(crate) struct BookRead<'a> {
    previous: Option<(Arc<PastHeat>, PastBook)>,
    clock: &'a mut dyn FnMut() -> Option<Instant>,
    read: Option<HeldBook>,
}

impl<'a> BookRead<'a> {
    /// `previous`, the held book and what it was read from, when both are
    /// still held.
    pub(crate) fn new(
        previous: Option<(Arc<PastHeat>, PastBook)>,
        clock: &'a mut dyn FnMut() -> Option<Instant>,
    ) -> Self {
        Self {
            previous,
            clock,
            read: None,
        }
    }

    /// The book over `[from_ms, until_ms)` and `lead` ([`project_past_heat`](crate::projection::project_past_heat)),
    /// continued from the last read where it can be; with `budget_ms`, read
    /// at most that much further ([`read_book`]). Also where this read began
    /// and stopped ([`BookSpan`]).
    pub(crate) fn read(
        &mut self,
        history: &LiquidityHistory,
        blocks: (i64, i64),
        lead: (i64, bool),
        prices: PriceWindow,
        grouping: EffectiveGrouping,
        budget_ms: Option<i64>,
    ) -> (Arc<PastHeat>, BookSpan) {
        let started = (self.clock)();
        let (heat, book, outcome, span) = read_book(
            history,
            (blocks, budget_ms),
            lead,
            prices,
            grouping,
            self.previous.take(),
        );
        let heat = Arc::new(heat);
        self.previous = book.map(|mut book| {
            book.of = Arc::downgrade(&heat);
            (Arc::clone(&heat), book)
        });
        let cost_us = started.zip((self.clock)()).map_or(0, |(started, ended)| {
            let micros = ended.saturating_duration_since(started).as_micros();
            u64::try_from(micros).unwrap_or(u64::MAX)
        });
        self.read = outcome.map(|outcome| HeldBook { outcome, cost_us });
        (heat, span)
    }

    /// What the newest read was read from, or the last one when none was
    /// read; and what a read did.
    pub(crate) fn finish(self) -> (Option<PastBook>, Option<HeldBook>) {
        (self.previous.map(|(_, book)| book), self.read)
    }
}

/// Where a read of the held book began reading what no earlier read it went
/// on from had read, and where it stopped: `None` at the blocks' end.
pub(crate) type BookSpan = (i64, Option<i64>);

/// Read the book over `[blocks_from_ms, blocks_until_ms)` and its lead, as
/// [`project_past_heat`](crate::projection::project_past_heat) documents, going on from
/// `previous` where nothing it read can have changed. Returns what this read
/// was read from, when there was a book to read whether it continued, and
/// its [`BookSpan`].
///
/// With `budget_ms` the sweep reads at most that much market time past
/// where the read it goes on from stopped, or past the blocks' start when it
/// goes on from none, and stops there as a read made when the newest book
/// stood there stops: the next read goes on from its cut, so a book read
/// piece by piece is the one read at once.
pub(in crate::projection) fn read_book(
    history: &LiquidityHistory,
    ((blocks_from_ms, blocks_until_ms), budget_ms): ((i64, i64), Option<i64>),
    (lead_ms, lead_capped): (i64, bool),
    prices: PriceWindow,
    grouping: EffectiveGrouping,
    previous: Option<(Arc<PastHeat>, PastBook)>,
) -> (PastHeat, Option<PastBook>, Option<TapeFold>, BookSpan) {
    let lead_ms = lead_ms.max(0);
    let (from_ms, until_ms) = (
        blocks_from_ms.saturating_sub(lead_ms),
        blocks_until_ms.saturating_add(lead_ms),
    );
    let mut heat = PastHeat::empty(from_ms, until_ms, prices, grouping);
    (heat.lead_ms, heat.lead_capped) = (lead_ms, lead_capped);
    let config = history.config();
    let span_ms = until_ms - from_ms;
    if !config.lane_depth_drawn() || span_ms <= 0 {
        heat.bbo_lines = crate::projection::past_bbo_lines(history, from_ms, until_ms);
        return (heat, None, None, (blocks_until_ms, None));
    }
    let retained_ms = history.retention_start_ms();
    let start_ms = retained_ms.map_or(from_ms, |retained| retained.max(from_ms));
    // A read of the same book that cannot go on from its own last piece
    // reads again as far as that piece, and on from there: a refusal that
    // holds on every pass never keeps it from being whole.
    let reached_ms = previous
        .as_ref()
        .filter(|(held, _)| read_of(held) == read_of(&heat))
        .and_then(|(_, book)| book.through_ms);
    // The painter moves a book onto the axis but never onto other rows: a
    // read over the same blocks whose rows or grouping moved (a vertical
    // zoom regroups them) is read at once, so the last whole tape, read on
    // the old rows, never stands in for it.
    let axis_moved = previous.as_ref().is_some_and(|(held, _)| {
        let (blocks, prices, grouping) = read_of(held);
        blocks == read_of(&heat).0 && (prices, grouping) != (heat.prices, heat.effective_grouping)
    });
    let budget_ms = budget_ms.filter(|_| !axis_moved);
    let kept = kept(previous, &heat, history, start_ms);
    // Pieces go on from where the read this one continues stopped; a read
    // that goes on from none starts over at the blocks.
    let started_ms = match &kept {
        Ok(book) => book.through_ms.unwrap_or(blocks_until_ms),
        Err(_) => reached_ms.unwrap_or(blocks_from_ms),
    };
    // Past the newest book nothing was recorded to read: a read reaching it
    // reads what a whole read does.
    let recorded_until = history.latest_book_ms().unwrap_or(blocks_from_ms);
    let through_ms = budget_ms
        .map(|budget| started_ms.saturating_add(budget.max(1)))
        .filter(|through| *through < blocks_until_ms.min(recorded_until));
    // A read that stops short is the next read's to go on from, never drawn:
    // its lines and gaps wait for the whole read.
    let drawn = through_ms.is_none();
    if drawn {
        heat.bbo_lines = crate::projection::past_bbo_lines(history, from_ms, until_ms);
    }
    // A held tape near NOW re-reads its trail as the book arrives
    // ([`PastHeat::fits`]).
    heat.recorded_until_ms = history
        .latest_book_ms()
        .map_or(from_ms, |latest| latest.clamp(from_ms, until_ms));
    let fraction =
        |time_ms: i64| (time_ms.clamp(from_ms, until_ms) - from_ms) as f64 / span_ms as f64;
    let newest_ms = history.latest_book_ms().unwrap_or(until_ms);
    let window = GroupingWindow {
        start_ms,
        end_ms: until_ms,
        open_run_end_ms: through_ms.map_or(newest_ms, |through| newest_ms.min(through)),
        price_low: prices.low,
        price_high: prices.high,
    };
    let truncated_ms = history.truncated_through_ms();
    // No run that starts after the sweep's end is swept.
    let runs_until_ms = window.open_run_end_ms.saturating_add(1).min(until_ms);
    let (runs, cut) = match &kept {
        Ok(book) => sweep_resumable(
            history.runs_intersecting(book.sweep.cut_ms.saturating_sub(1), runs_until_ms),
            grouping,
            window,
            Some(&book.sweep),
            truncated_ms,
        ),
        Err(_) => sweep_resumable(
            history.runs_intersecting(start_ms, runs_until_ms),
            grouping,
            window,
            None,
            truncated_ms,
        ),
    };
    let recolour_before = (kept.as_ref().ok())
        .filter(|book| book.truncated_ms != truncated_ms)
        .and(truncated_ms);
    let outcome = Some(match &kept {
        Ok(_) => TapeFold::Continued,
        Err(cause) => TapeFold::Refolded(*cause),
    });
    let (mut settled_blocks, mut settled_beside) = kept
        .map(|book| (book.blocks, book.beside))
        .unwrap_or_default();
    let cut_ms = cut.as_ref().map_or(i64::MIN, |cut| cut.cut_ms);

    let (blocks_x0, blocks_x1) = (fraction(blocks_from_ms), fraction(blocks_until_ms));
    let mut rows = PriceRows::new(grouping, prices);
    let (mut blocks, mut beside) = (Vec::with_capacity(runs.len()), Vec::new());
    for run in &runs {
        let Some((y0, y1)) = rows.get(run.price_bucket) else {
            continue;
        };
        let (x0, x1) = (fraction(run.start_ms), fraction(run.end_ms));
        let settles = run.end_ms < cut_ms;
        // Cut where the blocks begin and end, so each piece is ranked with
        // the part of the tape it is drawn in.
        for (piece, (low, high, inside)) in [
            (f64::NEG_INFINITY, blocks_x0, false),
            (blocks_x0, blocks_x1, true),
            (blocks_x1, f64::INFINITY, false),
        ]
        .into_iter()
        .enumerate()
        {
            let (x0, x1) = (x0.max(low), x1.min(high));
            if x1 <= x0 {
                continue;
            }
            let order = (
                run.start_ms,
                run.end_ms,
                run.generation,
                side_key(run.side),
                run.price_bucket,
                piece as u8,
            );
            let draft = DraftCell {
                generation: run.generation,
                side: run.side,
                price_bucket: run.price_bucket,
                quantity: run.quantity,
                peak: run.peak,
                x0,
                x1,
                y0,
                y1,
                at_ms: run.since_ms,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            };
            if inside {
                blocks.push((order, draft, settles));
            } else {
                beside.push((order, draft, settles));
            }
        }
    }
    let key = HeatKey {
        scales: history,
        row_levels: crate::projection::heat_cells::row_levels(config, grouping),
    };
    if let Some(truncated_ms) = recolour_before {
        for band in (settled_blocks.settled.iter_mut())
            .chain(settled_beside.iter_mut())
            .filter(|band| band.at_ms < truncated_ms)
        {
            recolour(&mut band.cell, band.at_ms, band.peak, key, config);
        }
    }
    // A read that stops short keeps its bands for the next one and draws
    // none: only the whole read lays them out as cells.
    let (mut cells, settled_blocks) = inside(settled_blocks, blocks, (key, drawn), config);
    let (mut beside, settled_beside) = merged(settled_beside, beside, (key, drawn), config);
    // The insets take a budget of their own, nearest the window first; past
    // the budget is a labelled gap, never a dark strip.
    let distance = |cell: &HeatmapCell| (blocks_x0 - cell.x1).max(cell.x0 - blocks_x1);
    beside.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    let budget = config.max_visible_cells;
    let unread = (budget > 0 && beside.len() > budget).then(|| {
        let reach = distance(&beside[budget]);
        beside.retain(|cell| distance(cell) < reach);
        reach
    });
    finish_coloured(&mut beside, config);
    cells.extend(beside);
    heat.cells = cells;
    if config.show_gaps && drawn {
        heat.gaps = book_gaps(history, from_ms, until_ms, |time_ms| {
            Some(fraction(time_ms))
        });
        if let Some(reach) = unread {
            for (x0, x1) in [(0.0, blocks_x0 - reach), (blocks_x1 + reach, 1.0)] {
                if x1 > x0 {
                    heat.gaps.push(reason_gap(x0, x1, BOOK_BEYOND_LEAD));
                }
            }
        }
        if let Some(retained) = retained_ms.filter(|&retained| retained > from_ms)
            && !heat
                .gaps
                .iter()
                .any(|gap| gap.precedes_capture() && gap.x1 >= fraction(retained))
        {
            heat.gaps
                .push(reason_gap(0.0, fraction(retained), HISTORY_EVICTED));
        }
    }
    let book = cut.map(|sweep| PastBook {
        of: Weak::new(),
        epoch: CacheEpoch::of(history, history.config()),
        start_ms,
        scaled: history.heat_scale_at(sweep.cut_ms).is_some(),
        truncated_ms,
        sweep,
        through_ms,
        blocks: settled_blocks,
        beside: settled_beside,
    });
    (heat, book, outcome, (started_ms, through_ms))
}

/// The book nearest `tape`'s right edge, read at once over `budget_ms` of
/// its blocks back from [`PastTape::fold_anchor_ms`] and its lead, while the
/// whole book is still read piece by piece: drawn in its place, every
/// stretch it does not reach is a [`BOOK_PENDING`](crate::projection::model::BOOK_PENDING)
/// gap ([`PastHeat::placed`]). `previous` is returned again while it was read
/// over the same stretch, lead, rows and grouping and no book was recorded
/// since that it ended short of ([`PastHeat::fits`]), so a fold going on
/// reads it once. Its bands are dated and coloured as the whole read's are: the
/// whole book drawn after it recolours none.
pub(crate) fn read_near_end(
    history: &LiquidityHistory,
    tape: &PastTape,
    (lead, prices, grouping): ((i64, bool), PriceWindow, EffectiveGrouping),
    budget_ms: i64,
    previous: Option<&Arc<PastHeat>>,
) -> Arc<PastHeat> {
    let anchor_ms = tape.fold_anchor_ms();
    let blocks = (
        anchor_ms.saturating_sub(budget_ms).max(tape.from_ms),
        anchor_ms,
    );
    let lead_ms = lead.0.max(0);
    let read = (
        (
            blocks.0.saturating_sub(lead_ms),
            blocks.1.saturating_add(lead_ms),
            lead_ms,
            lead.1,
        ),
        prices,
        grouping,
    );
    if let Some(previous) = previous.filter(|previous| {
        read_of(previous) == read && previous.fits(history, prices, grouping, lead)
    }) {
        return Arc::clone(previous);
    }
    Arc::new(read_book(history, (blocks, None), lead, prices, grouping, None).0)
}

/// What a read of `heat`'s blocks, its sweep starting at `start_ms`, may go
/// on from, out of `previous`; otherwise why the whole book is read again.
fn kept(
    previous: Option<(Arc<PastHeat>, PastBook)>,
    heat: &PastHeat,
    history: &LiquidityHistory,
    start_ms: i64,
) -> Result<PastBook, TapeRefold> {
    let (held, book) = previous.ok_or(TapeRefold::Unsealed)?;
    refold_if(book.of.as_ptr() != Arc::as_ptr(&held), TapeRefold::Unsealed)?;
    refold_if(read_of(&held) != read_of(heat), TapeRefold::Moved)?;
    let epoch = CacheEpoch::of(history, history.config());
    refold_if(
        epoch.settings != book.epoch.settings,
        TapeRefold::FoldSettings,
    )?;
    refold_if(epoch.history != book.epoch.history, TapeRefold::Coverage)?;
    let cut_ms = book.sweep.cut_ms;
    refold_if(cut_ms <= start_ms, TapeRefold::Unsealed)?;
    // A reset clears the book, and retention moves where the window's sweep
    // begins. A truncation drops the runs that ended by its cutoff and starts
    // the standing ones there: up to the window's start that only dates them
    // ([`sweep_resumable`]), after it a run starts inside the window.
    refold_if(
        book.start_ms != start_ms
            || history
                .latest_book_ms()
                .is_none_or(|latest| latest < cut_ms)
            || (history.truncated_through_ms()).is_some_and(|cutoff| cutoff > start_ms),
        TapeRefold::HistoryCut,
    )?;
    refold_if(
        !book.scaled || history.heat_scale_at(cut_ms).is_none(),
        TapeRefold::Unscaled,
    )?;
    Ok(book)
}

/// What a book is read over: its blocks and lead, axis and grouping.
fn read_of(heat: &PastHeat) -> ((i64, i64, i64, bool), PriceWindow, EffectiveGrouping) {
    (
        (heat.from_ms, heat.until_ms, heat.lead_ms, heat.lead_capped),
        heat.prices,
        heat.effective_grouping,
    )
}

/// `settled` and `fresh`, both in read order, as one read's bands when
/// `drawn`, and the bands that settle: `settled` and the fresh ones that do.
fn merged(
    settled: Vec<Settled>,
    fresh: Vec<(Order, DraftCell, bool)>,
    (key, drawn): (HeatKey<'_>, bool),
    config: &HeatmapConfig,
) -> (Vec<HeatmapCell>, Vec<Settled>) {
    let mut cells = Vec::with_capacity(if drawn {
        settled.len() + fresh.len()
    } else {
        0
    });
    let mut kept = Vec::with_capacity(settled.len() + fresh.len());
    let mut settled = settled.into_iter().peekable();
    let mut draw = |cell: &HeatmapCell| {
        if drawn {
            cells.push(cell.clone());
        }
    };
    for (order, draft, settles) in fresh {
        while let Some(band) = settled.next_if(|band| band.order < order) {
            draw(&band.cell);
            kept.push(band);
        }
        if settles {
            let band = Settled::coloured(order, draft, key, config);
            draw(&band.cell);
            kept.push(band);
        } else if drawn {
            draw(&coloured(draft, key, config));
        }
    }
    for band in settled {
        draw(&band.cell);
        kept.push(band);
    }
    (cells, kept)
}

/// The bands inside the blocks as [`finish_coloured`] keeps them, out of
/// `bands` and `fresh`, both in read order, when `drawn`, and the bands that
/// settle. Past the cell cap, the settled bands are kept in the cap's order,
/// so a read ranks only its fresh bands and takes the strongest of both.
fn inside(
    mut bands: Inside,
    fresh: Vec<(Order, DraftCell, bool)>,
    (key, drawn): (HeatKey<'_>, bool),
    config: &HeatmapConfig,
) -> (Vec<HeatmapCell>, Inside) {
    let (mut settles, mut open): (Vec<Settled>, Vec<Settled>) = (Vec::new(), Vec::new());
    for (order, draft, settled) in fresh {
        let band = Settled::coloured(order, draft, key, config);
        if settled {
            settles.push(band);
        } else {
            open.push(band);
        }
    }
    let limit = config.max_visible_cells;
    let capped = bands.settled.len() + settles.len() + open.len() > limit;
    let order: fn(&Settled, &Settled) -> Ordering = if capped {
        |a, b| held_cap_key(&a.cell, a.order).cmp(&held_cap_key(&b.cell, b.order))
    } else {
        |a, b| a.order.cmp(&b.order)
    };
    let rank = |bands: &mut Vec<Settled>| rank_held(bands, |band| &band.cell);
    if bands.ranked != capped {
        if capped {
            rank(&mut bands.settled);
        } else {
            bands.settled.sort_unstable_by(order);
        }
        bands.ranked = capped;
    }
    if capped {
        rank(&mut settles);
        rank(&mut open);
    }
    merge(&mut bands, settles, order);
    let cells = if drawn && config.show_liquidity {
        let mut cells = Vec::with_capacity(limit.min(bands.settled.len() + open.len()));
        let mut from = 0;
        for (band, at) in places(&bands.settled, open, order) {
            let room = limit.saturating_sub(cells.len());
            let before = &bands.settled[from..at];
            cells.extend(before.iter().take(room).map(|band| band.cell.clone()));
            from = at;
            if cells.len() >= limit {
                break;
            }
            cells.push(band.cell);
        }
        let rest = limit.saturating_sub(cells.len());
        let tail = &bands.settled[from.min(bands.settled.len())..];
        cells.extend(tail.iter().take(rest).map(|band| band.cell.clone()));
        cells.truncate(limit);
        cells
    } else {
        Vec::new()
    };
    (cells, bands)
}

/// `bands`' settled bands and `settles`, both sorted by `order`, as its
/// settled bands, through its spare buffer.
fn merge(bands: &mut Inside, settles: Vec<Settled>, order: fn(&Settled, &Settled) -> Ordering) {
    if settles.is_empty() {
        return;
    }
    let places: Vec<(Settled, usize)> = places(&bands.settled, settles, order).collect();
    let merged = &mut bands.spare;
    merged.clear();
    merged.reserve(bands.settled.len() + places.len());
    let (mut settled, mut from) = (bands.settled.drain(..), 0);
    for (band, at) in places {
        merged.extend(settled.by_ref().take(at - from));
        merged.push(band);
        from = at;
    }
    merged.extend(settled);
    std::mem::swap(&mut bands.settled, &mut bands.spare);
}

/// Each of `few`, sorted by `order`, with where it goes among `many`,
/// sorted alike: the bands of `many` it precedes begin there. Keys never
/// tie, since a band's place among the drafts breaks every tie.
fn places(
    many: &[Settled],
    few: Vec<Settled>,
    order: fn(&Settled, &Settled) -> Ordering,
) -> impl Iterator<Item = (Settled, usize)> {
    let at: Vec<usize> = few
        .iter()
        .map(|band| many.partition_point(|settled| order(settled, band).is_lt()))
        .collect();
    few.into_iter().zip(at)
}

fn refold_if(refolds: bool, cause: TapeRefold) -> Result<(), TapeRefold> {
    if refolds { Err(cause) } else { Ok(()) }
}
