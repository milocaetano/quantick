//! The live book on the tape: read from the history on every frame, on that
//! frame's own clock, and carried from its last confirmation out to the
//! lane's live edge while the book is still confirming.
//! The exact lane draws the chunks of market time the book has passed from
//! their sealed tiles ([`chunk_tiles`]) and sweeps only the open chunk. An
//! averaged lane is folded once per closed run instead ([`LaneFold`]), on
//! bins that never move with the clock.

use rust_decimal::Decimal;

use std::collections::BTreeMap;

use quantick_orderbook::OrderBook;

use super::heat_cells::{
    DraftCell, HeatKey, PriceRows, book_gaps, finish_capped, finish_coloured, finish_with_priority,
};
use super::model::{
    BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BookSource, GapPrimitive, HeatmapCell, PriceWindow,
};
use crate::LiquidityHistory;
use crate::grouping::{EffectiveGrouping, GroupingWindow, bucket_for_price};
use crate::history::{HistoryStatus, RestingSide};
use crate::timeline::BarTimeline;

pub(in crate::projection) mod chunk_tiles;
mod lane_fold;

use lane_fold::DepthRun;
pub use lane_fold::LaneFold;

#[cfg(test)]
#[path = "lane_heat/tests.rs"]
mod cap_tests;
#[cfg(test)]
#[path = "lane_heat/edge_tests.rs"]
mod edge_tests;
#[cfg(test)]
#[path = "lane_heat/lead_tests.rs"]
mod lead_tests;

/// The longest stretch the live book is carried past its last confirmation.
///
/// A connected book confirms every 50 ms (MT5) or 100 ms (Binance), and its
/// stamps can trail the tape clock (17-152 ms measured on WIN). Past half a
/// second the book has stopped confirming and the empty stretch is honest.
pub const BOOK_CARRY_MAX_MS: i64 = 500;

/// Share of its observed alpha a carried band is drawn at: the same wall,
/// visibly fainter, so carried depth never passes for observed depth.
pub const CARRIED_BOOK_ALPHA: f32 = 0.45;

/// Whether a book confirmed at `confirmed_ms` is still the current book at
/// `now_ms`: it confirmed no more than [`BOOK_CARRY_MAX_MS`] before, or at
/// or after `now_ms`. A stamp ahead of a trade-anchored clock is the newest
/// book there is, never an expired one; past the bound the book stopped
/// confirming.
/// The one staleness rule, shared by the worker and the pane: a current row is
/// never drawn carried, so its alpha cannot flip between publications.
#[must_use]
pub const fn book_is_current(now_ms: i64, confirmed_ms: i64) -> bool {
    now_ms.saturating_sub(confirmed_ms) <= BOOK_CARRY_MAX_MS
}

/// The stretch the live book is carried over: from its last confirmation to
/// the lane's live edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookCarry {
    /// The last confirmation: observed depth ends here.
    pub from_ms: i64,
    /// The lane's live edge: carried depth ends here.
    pub until_ms: i64,
}

/// Whether the live book is carried to `live_edge_ms`, and over what.
///
/// Never across a gap, a disconnect or a resync (each of them closes the
/// generation, and with it every open level), never before a book exists,
/// and never past [`BOOK_CARRY_MAX_MS`] after the last confirmation: a book
/// that stopped confirming is not the book any more.
#[must_use]
pub fn book_carry(history: &LiquidityHistory, live_edge_ms: i64) -> Option<BookCarry> {
    if !history.is_synchronized() {
        return None;
    }
    let from_ms = history.latest_book_ms()?;
    let span_ms = live_edge_ms.checked_sub(from_ms)?;
    (span_ms > 0 && book_is_current(live_edge_ms, from_ms)).then_some(BookCarry {
        from_ms,
        until_ms: live_edge_ms,
    })
}

/// The synchronized book's generation and source, while it is still
/// current at the lane's live edge ([`book_is_current`]).
fn current_source(history: &LiquidityHistory, live_edge_ms: i64) -> Option<(u64, BookSource)> {
    synced_source(history).filter(|(_, source)| book_is_current(live_edge_ms, source.event_ms))
}

/// The synchronized book's generation and source, however long ago it last
/// confirmed: the last known book, until a gap says there is none.
fn synced_source(history: &LiquidityHistory) -> Option<(u64, BookSource)> {
    let HistoryStatus::Synced {
        generation,
        last_event_ms,
        ..
    } = history.status()
    else {
        return None;
    };
    Some((
        generation,
        BookSource {
            update_id: history.book().last_update_id(),
            event_ms: last_event_ms,
        },
    ))
}

/// What the lane's live edge at `live_edge_ms` decides of the live book:
/// where its carry starts, and whether its rows are current. Two edges with
/// the same answer draw the same book, the later one carried further
/// ([`super::MarketTransform::carrying_to_now`]).
pub(crate) fn carry_state(history: &LiquidityHistory, live_edge_ms: i64) -> (Option<i64>, bool) {
    (
        book_carry(history, live_edge_ms).map(|carry| carry.from_ms),
        current_source(history, live_edge_ms).is_some(),
    )
}

/// One book's rows over one price window: each row's exact quantity
/// ([`current_quantities`]), and what it is coloured by ([`open_peaks`]).
type BookRows = Vec<((RestingSide, Decimal), (Decimal, Decimal, i64))>;

/// The current book's rows, read again only when the book, its grouping or
/// the price window changes: a request over an unchanged book scans
/// nothing. A book without an update id is read every time, since nothing
/// then says it is unchanged.
#[derive(Debug, Default)]
pub(crate) struct CurrentRows {
    /// The history's epoch (which names the book's generation), the book's
    /// last update id, the grouping and the window the rows were read for.
    key: Option<(u64, u64, EffectiveGrouping, PriceWindow)>,
    rows: BookRows,
    #[cfg(test)]
    pub(super) scans: usize,
}

impl CurrentRows {
    fn read(
        &mut self,
        history: &LiquidityHistory,
        source: BookSource,
        prices: PriceWindow,
        grouping: EffectiveGrouping,
    ) -> &BookRows {
        let key = source
            .update_id
            .map(|update_id| (history.epoch(), update_id, grouping, prices));
        if key.is_none() || key != self.key {
            let peaks = open_peaks(history, prices, grouping);
            self.rows = current_quantities(history.book(), prices, grouping)
                .into_iter()
                .map(|(row, (quantity, peak))| {
                    // A row no run holds yet is dated by the book itself.
                    let (peak, since_ms) =
                        (peaks.get(&row).copied()).unwrap_or((peak, source.event_ms));
                    (row, (quantity, peak, since_ms))
                })
                .collect();
            self.key = key;
            #[cfg(test)]
            {
                self.scans += 1;
            }
        }
        &self.rows
    }
}

/// The book's quantity in every row the window shows any of, summed over
/// whole buckets as the grouped runs are: a row the window's edge cuts
/// still reads every level it holds. Beside it, the row's largest capture
/// bucket ([`crate::grouping::VisualLiquidityRun::peak`]).
fn current_quantities(
    book: &OrderBook,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> BTreeMap<(RestingSide, Decimal), (Decimal, Decimal)> {
    let low = bucket_for_price(prices.low, grouping);
    let high = bucket_for_price(prices.high, grouping) + grouping.bucket_width;
    // A row of one capture bucket is its own peak.
    let base = (grouping.multiple > 1).then_some(EffectiveGrouping {
        multiple: 1,
        bucket_width: grouping.base_width,
        ..grouping
    });
    let mut bases: BTreeMap<(RestingSide, Decimal, Decimal), Decimal> = BTreeMap::new();
    for (side, levels) in [
        (RestingSide::Bid, book.bids()),
        (RestingSide::Ask, book.asks()),
    ] {
        for (&price, &quantity) in levels.range(low..high) {
            let row = bucket_for_price(price, grouping);
            let level = base.map_or(row, |base| bucket_for_price(price, base));
            *bases.entry((side, row, level)).or_insert(Decimal::ZERO) += quantity;
        }
    }
    let mut quantities = BTreeMap::new();
    for ((side, row, _), quantity) in bases {
        let (sum, peak) = quantities
            .entry((side, row))
            .or_insert((Decimal::ZERO, Decimal::ZERO));
        *sum += quantity;
        *peak = (*peak).max(quantity);
    }
    quantities
}

/// What each row of the window is coloured by: its largest open run in the
/// run history and when that run began (the newest of equal ones), as
/// [`crate::grouping::VisualLiquidityRun::peak`] and `since_ms` are. The
/// book's exact size breathes inside a run at every update; coloured by the
/// run, a current row has the colour of the band beside it and changes only
/// when its own level does.
fn open_peaks(
    history: &LiquidityHistory,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> BTreeMap<(RestingSide, Decimal), (Decimal, i64)> {
    let low = bucket_for_price(prices.low, grouping);
    let high = bucket_for_price(prices.high, grouping) + grouping.bucket_width;
    let HistoryStatus::Synced { generation, .. } = history.status() else {
        return BTreeMap::new();
    };
    let mut peaks = BTreeMap::new();
    for run in history.open_runs() {
        if run.generation != generation
            || run.quantity <= Decimal::ZERO
            || !(low..high).contains(&run.price_bucket)
        {
            continue;
        }
        let row = (run.side, bucket_for_price(run.price_bucket, grouping));
        let held = peaks.entry(row).or_insert((run.quantity, run.start_ms));
        *held = (*held).max((run.quantity, run.start_ms));
    }
    peaks
}

/// The book's bands on the lane of `timeline`, coloured on the scale each
/// began under, as the settled half's are. Returns the bands, how many the
/// cell cap dropped, and the one book the current rows were read from.
#[cfg(test)]
pub(super) fn project_lane_heat(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> (Vec<HeatmapCell>, usize, Option<BookSource>) {
    let mut fold = LaneFold::default();
    project_lane_heat_scaled(history, timeline, prices, grouping, &mut fold)
}

/// The coverage gaps inside the averaged native tape's lead, placed as its
/// bands are ([`GapPrimitive::lead_span`]). Without them the inset would read
/// a hole in the record as an empty book; a gap still open past the opening
/// is left to the settled half. Where the lead reaches before the retained
/// book, that stretch is marked as before capture; where the lead stopped at its
/// cap ([`MAX_LEAD_SHARE`](crate::projection::MAX_LEAD_SHARE)), the inset farther out is
/// [`BOOK_BEYOND_LEAD`].
pub(super) fn lead_gaps(history: &LiquidityHistory, timeline: &BarTimeline) -> Vec<GapPrimitive> {
    let config = history.config();
    let lead_ms = timeline.lane_lead_ms();
    let (Some((lane_start_ms, lane_end_ms)), Some(opening), Some(first)) = (
        timeline.lane_bounds_ms(),
        timeline
            .lane_start_ms()
            .and_then(|start| timeline.locate_in_lane_clamped(start)),
        // With nothing captured the settled half marks the whole chart.
        history.coverage_segments().next(),
    ) else {
        return Vec::new();
    };
    // A lead cut at its cap leaves the inset farther out unread: it is a
    // gap out to the pane's edge, never a dark strip. A lane with no time
    // span reads no lead at all, and its whole inset is that gap.
    let capped = timeline.lane_lead_capped();
    // Gated as the lead's bands are: only a tape that draws its book.
    if (lead_ms <= 0 && !capped)
        || !(config.live_lane.depth_time_averaging && config.lane_depth_drawn())
        || !config.show_gaps
    {
        return Vec::new();
    }
    let window_ms = (lane_end_ms - lane_start_ms).max(1) as f64;
    let fraction = |time_ms: i64| (time_ms - lane_start_ms) as f64 / window_ms;
    let from_ms = lane_start_ms.saturating_sub(lead_ms);
    let captured_ms = history
        .retention_start_ms()
        .map_or(first.start_ms, |retained| retained.max(first.start_ms))
        .max(from_ms);
    // Read a millisecond past the opening: a gap that ends at it stays here,
    // one still open past it reads beyond zero and is the settled half's.
    let mut gaps = if captured_ms <= lane_start_ms {
        book_gaps(history, captured_ms, lane_start_ms + 1, None, |time_ms| {
            Some(fraction(time_ms))
        })
    } else {
        Vec::new()
    };
    gaps.retain(|gap| gap.x1 <= 0.0);
    let far = if capped {
        f64::NEG_INFINITY
    } else {
        fraction(from_ms)
    };
    // Before capture comes first: a book never recorded is not one left unread.
    // A capture that began inside the window leaves the whole lead before it.
    if captured_ms > from_ms {
        gaps.push(GapPrimitive {
            from_generation: None,
            to_generation: Some(first.generation),
            x0: far,
            x1: fraction(captured_ms.min(lane_start_ms)),
            reason: BEFORE_CAPTURE.to_owned(),
            lead_span: None,
        });
    } else if capped {
        gaps.push(GapPrimitive {
            from_generation: None,
            to_generation: None,
            x0: far,
            x1: fraction(from_ms),
            reason: BOOK_BEYOND_LEAD.to_owned(),
            lead_span: None,
        });
    }
    gaps.into_iter()
        .map(|gap| GapPrimitive {
            x0: opening.normalized,
            x1: opening.normalized,
            lead_span: Some((gap.x0, gap.x1)),
            ..gap
        })
        .collect()
}

/// Exact runs as the lane draws them.
fn depth_runs(runs: Vec<crate::grouping::VisualLiquidityRun>) -> Vec<DepthRun> {
    runs.into_iter()
        .map(|run| DepthRun {
            run,
            time_averaged: false,
        })
        .collect()
}

/// [`project_lane_heat`] on a lane `fold` kept between requests: an averaged
/// lane folds only the runs closed since the last one.
pub(super) fn project_lane_heat_scaled(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
    fold: &mut LaneFold,
) -> (Vec<HeatmapCell>, usize, Option<BookSource>) {
    let config = history.config();
    let Some((lane_start_ms, lane_end_ms)) = timeline.lane_bounds_ms() else {
        return (Vec::new(), 0, None);
    };
    if !config.depth_visible_anywhere() {
        return (Vec::new(), 0, None);
    }
    let averaging = config.live_lane.depth_time_averaging;
    let start_ms = history
        .retention_start_ms()
        .map_or(lane_start_ms, |retained| retained.max(lane_start_ms));
    let carry = book_carry(history, lane_end_ms);
    let open_run_end_ms = carry.map_or_else(
        || history.latest_book_ms().unwrap_or(lane_end_ms),
        |carry| carry.until_ms,
    );
    let window = GroupingWindow {
        start_ms,
        end_ms: lane_end_ms,
        open_run_end_ms,
        price_low: prices.low,
        price_high: prices.high,
    };
    let heat_key = HeatKey {
        scales: history,
        row_levels: super::heat_cells::row_levels(config, grouping),
    };
    let x = |time_ms: i64| {
        timeline
            .locate_in_lane_clamped(time_ms)
            .map(|position| position.normalized)
    };
    let mut rows = PriceRows::new(grouping, prices);
    let (runs, lead, sealed) = if averaging {
        // Only the averaged native book is drawn on the dots' inset clock, so
        // only it reads the older depth under the inset left of the oldest
        // dot, on the bins and in the mode the window chose without it.
        let lead_start_ms = lane_start_ms.saturating_sub(timeline.lane_lead_ms());
        let (runs, lead) = fold.project_with_lead(
            history,
            grouping,
            window,
            history
                .latest_book_ms()
                .unwrap_or(lane_end_ms)
                .min(lane_end_ms),
            config.max_visible_cells,
            history
                .retention_start_ms()
                .map_or(lead_start_ms, |retained| retained.max(lead_start_ms)),
        );
        (runs, lead, chunk_tiles::ChunkRead::default())
    } else {
        fold.clear();
        let cut = chunk_tiles::ChunkCut::new(
            history,
            (grouping, prices),
            lane_end_ms - lane_start_ms,
            (lane_start_ms, lane_end_ms),
            open_run_end_ms,
        );
        let mut sealed = fold
            .tiles
            .read(&cut, &mut rows, |time_ms| x(time_ms).unwrap_or_default());
        let runs = depth_runs(std::mem::take(&mut sealed.fresh));
        (runs, Vec::new(), sealed)
    };
    // The lead keeps its x clamped to the opening and carries its span on
    // the lane's own clock, which runs on below zero there.
    let window_ms = (lane_end_ms - lane_start_ms).max(1) as f64;
    let fraction = |time_ms: i64| (time_ms - lane_start_ms) as f64 / window_ms;
    // A run's bands, each with the instant it begins and its part: the
    // observed stretch, then the carried one. Only an open level reaches
    // past the last confirmation, and only when the book is carried.
    // At most two, so held inline: a pass over every run allocates none.
    let bands = |depth: &DepthRun, in_lead: bool, rows: &mut PriceRows| {
        let run = &depth.run;
        let mut bands: [Option<(i64, usize, DraftCell)>; 2] = [None, None];
        let Some((y0, y1)) = rows.get(run.price_bucket) else {
            return bands.into_iter().flatten();
        };
        let observed_end_ms = carry.map_or(run.end_ms, |carry| run.end_ms.min(carry.from_ms));
        for (part, (from_ms, to_ms, carried)) in [
            (run.start_ms, observed_end_ms, false),
            (observed_end_ms, run.end_ms, true),
        ]
        .into_iter()
        .enumerate()
        {
            if to_ms <= from_ms || (carried && averaging) {
                continue;
            }
            let lead_span = in_lead.then(|| (fraction(from_ms), fraction(to_ms)));
            if let (Some(x0), Some(x1)) = (x(from_ms), x(to_ms))
                && (x1 > x0 || in_lead)
            {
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
                    carried,
                    time_averaged: depth.time_averaged,
                    current_book: false,
                    lead_span,
                };
                bands[part] = Some((from_ms, part, draft));
            }
        }
        bands.into_iter().flatten()
    };
    // Current rows read their quantity from the authoritative synchronized
    // book and their colour from the run history, as the bands beside them
    // do. With averaging they fill the lane from the confirmation to the
    // live edge; without it they claim no lane time and stand at the edge for the
    // forward preview alone. They are never carried. A book with no update
    // for a while is still the last known book: the preview keeps its rows,
    // which then claim no lane time either.
    let confirmed = current_source(history, lane_end_ms);
    let source = if config.live_lane.forward_book_preview {
        confirmed.or_else(|| synced_source(history))
    } else {
        confirmed.filter(|_| averaging)
    };
    let mut current = Vec::new();
    if let Some((generation, source)) = source
        && let Some(x1) = x(lane_end_ms)
        && let Some(x0) = if averaging && confirmed.is_some() {
            x(source.event_ms)
        } else {
            Some(x1)
        }
    {
        let read = fold.current.read(history, source, prices, grouping);
        for &((side, price_bucket), (quantity, peak, since_ms)) in read {
            if let Some((y0, y1)) = rows.get(price_bucket) {
                current.push(DraftCell {
                    generation,
                    side,
                    price_bucket,
                    quantity,
                    peak,
                    x0,
                    x1,
                    y0,
                    y1,
                    at_ms: since_ms,
                    carried: false,
                    time_averaged: false,
                    current_book: true,
                    lead_span: None,
                });
            }
        }
    }
    let mut drafts = Vec::with_capacity(runs.len() + current.len());
    let mut orders: Vec<chunk_tiles::Order> = Vec::with_capacity(runs.len());
    for depth in &runs {
        let order = chunk_tiles::order_of(&depth.run);
        for (_, _, draft) in bands(depth, false, &mut rows) {
            drafts.push(draft);
            orders.push(order);
        }
    }
    let mut lead_drafts: Vec<DraftCell> = lead
        .iter()
        .flat_map(|run| bands(run, true, &mut rows))
        .map(|band| band.2)
        .collect();
    let (mut cells, mut dropped) = if averaging {
        drafts.extend(current);
        finish_with_priority(drafts, heat_key, config, true)
    } else {
        // The current book's rows, one a row on screen, come first: the
        // lane's bands share what they leave of the cap.
        let (current, cut) = finish_capped(current, heat_key, config, config.max_visible_cells);
        let room = (config.max_visible_cells)
            .saturating_sub(sealed.cells.len())
            .saturating_sub(current.len());
        let (mut fresh, dropped) = finish_capped(drafts, heat_key, config, room);
        fresh.extend(current);
        let mut cells = in_sweep_order(sealed.cells, fresh, &orders, dropped == 0);
        // Only a cap below one band a chunk leaves more: cut it across the
        // window.
        let over = cells.len().saturating_sub(config.max_visible_cells);
        if over > 0 {
            finish_coloured(&mut cells, config);
        }
        (cells, cut + dropped + sealed.dropped + over)
    };
    // The lead only takes what the lane left of the cap, newest first: it
    // never displaces a band of the lane's own window.
    let lead_end = |draft: &DraftCell| draft.lead_span.map_or(f64::NEG_INFINITY, |span| span.1);
    lead_drafts.sort_by(|a, b| lead_end(b).total_cmp(&lead_end(a)));
    let room = config.max_visible_cells.saturating_sub(cells.len());
    dropped += lead_drafts.len().saturating_sub(room);
    lead_drafts.truncate(room);
    cells.extend(finish_with_priority(lead_drafts, heat_key, config, false).0);
    (cells, dropped, source.map(|(_, source)| source))
}

/// The sealed chunks' bands and the fresh ones, in the order one sweep of
/// the window lists their runs, then the current book's rows: what the
/// lane drew before its chunks were sealed. `fresh` holds one band for each
/// of `orders` first, in their order, when `in_order` (the cap dropped
/// none of them); otherwise the cap's order is kept after the sealed bands.
fn in_sweep_order(
    sealed: Vec<(chunk_tiles::Order, HeatmapCell)>,
    fresh: Vec<HeatmapCell>,
    orders: &[chunk_tiles::Order],
    in_order: bool,
) -> Vec<HeatmapCell> {
    let mut cells = Vec::with_capacity(sealed.len() + fresh.len());
    let mut fresh = fresh.into_iter();
    let mut sealed = sealed;
    // A tile lists its chunk's runs by their own start; the window clips
    // the first chunk's.
    sealed.sort_unstable_by_key(|(order, _)| *order);
    if in_order {
        let mut runs = orders.iter().zip(fresh.by_ref()).peekable();
        for (order, cell) in sealed {
            while let Some((_, earlier)) = runs.next_if(|(other, _)| **other < order) {
                cells.push(earlier);
            }
            cells.push(cell);
        }
        cells.extend(runs.map(|(_, cell)| cell));
    } else {
        cells.extend(sealed.into_iter().map(|(_, cell)| cell));
    }
    cells.extend(fresh);
    cells
}

#[cfg(test)]
#[path = "lane_heat_tests.rs"]
mod lane_heat_tests;
