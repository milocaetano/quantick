//! The live book on the tape: read from the history on every frame, on that
//! frame's own clock, and carried from its last confirmation out to the
//! lane's live edge while the book is still confirming.
//! Native rows reuse the captured RLE intervals directly; only wider display
//! rows require another quantity sweep. An averaged lane is folded once per
//! closed run instead ([`LaneFold`]), on bins that never move with the clock.

use rust_decimal::Decimal;

use std::collections::BTreeMap;

use quantick_orderbook::{BookSide, OrderBook};

use super::heat_cells::{DraftCell, HeatKey, PriceRows, book_gaps, finish_with_priority};
use super::model::{
    BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BookSource, GapPrimitive, HeatmapCell, PriceWindow,
};
use crate::grouping::{EffectiveGrouping, GroupingWindow, bucket_for_price};
use crate::history::{HistoryStatus, LiquidityHistory, RestingSide};
use crate::timeline::BarTimeline;

mod lane_cap;
mod lane_fold;
mod run_cache;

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
    let HistoryStatus::Synced {
        generation,
        last_event_ms,
        ..
    } = history.status()
    else {
        return None;
    };
    book_is_current(live_edge_ms, last_event_ms).then(|| {
        (
            generation,
            BookSource {
                update_id: history.book().last_update_id(),
                event_ms: last_event_ms,
            },
        )
    })
}

/// One book's rows over one price window, as [`current_quantities`] reads them.
type BookRows = Vec<((RestingSide, Decimal), Decimal)>;

/// The current book's rows, read again only when the book, its grouping or
/// the price window changes: a request over an unchanged book scans
/// nothing. A book without an update id is read every time, since nothing
/// then says it is unchanged.
#[derive(Debug, Default)]
pub(crate) struct CurrentRows {
    /// The book generation, its last update id, the grouping and the
    /// window the rows were read for.
    key: Option<(u64, u64, EffectiveGrouping, PriceWindow)>,
    rows: BookRows,
    #[cfg(test)]
    pub(super) scans: usize,
}

impl CurrentRows {
    fn read(
        &mut self,
        history: &LiquidityHistory,
        (generation, source): (u64, BookSource),
        prices: PriceWindow,
        grouping: EffectiveGrouping,
    ) -> &BookRows {
        let key = source
            .update_id
            .map(|update_id| (generation, update_id, grouping, prices));
        if key.is_none() || key != self.key {
            self.rows = current_quantities(history.book(), prices, grouping)
                .into_iter()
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
/// still reads every level it holds.
fn current_quantities(
    book: &OrderBook,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> BTreeMap<(RestingSide, Decimal), Decimal> {
    let low = bucket_for_price(prices.low, grouping);
    let high = bucket_for_price(prices.high, grouping) + grouping.bucket_width;
    let mut quantities = BTreeMap::new();
    for (side, levels) in [
        (RestingSide::Bid, book.bids()),
        (RestingSide::Ask, book.asks()),
    ] {
        for (&price, &quantity) in levels.range(low..high) {
            *quantities
                .entry((side, bucket_for_price(price, grouping)))
                .or_insert(Decimal::ZERO) += quantity;
        }
    }
    quantities
}

/// The book's bands on the lane of `timeline`, coloured against `reference`
/// (the settled half's, so a wall reads the same on both panes). Returns the
/// bands, how many the cell cap dropped, and the one book the current rows
/// were read from.
#[cfg(test)]
pub(super) fn project_lane_heat(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
    reference: Decimal,
) -> (Vec<HeatmapCell>, usize, Option<BookSource>) {
    let mut fold = LaneFold::default();
    project_lane_heat_folded(history, timeline, prices, grouping, reference, &mut fold)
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
        book_gaps(history, captured_ms, lane_start_ms + 1, |time_ms| {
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

/// [`project_lane_heat_scaled`] with no measured book scale.
#[cfg(test)]
pub(super) fn project_lane_heat_folded(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
    reference: Decimal,
    fold: &mut LaneFold,
) -> (Vec<HeatmapCell>, usize, Option<BookSource>) {
    let key = (reference, None);
    project_lane_heat_scaled(history, timeline, prices, grouping, key, fold)
}

/// [`project_lane_heat`] on a lane `fold` kept between requests: an averaged
/// lane folds only the runs closed since the last one. Bands colour on the
/// settled half's book scale, falling back to `reference` without one.
pub(super) fn project_lane_heat_scaled(
    history: &LiquidityHistory,
    timeline: &BarTimeline,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
    (reference, scale): (Decimal, Option<super::HeatScale>),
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
    let (mut runs, lead, held) = if averaging {
        // Only the averaged native book is drawn on the dots' inset clock, so
        // only it reads the older depth under the inset left of the oldest
        // dot, on the bins and in the mode the window chose without it.
        fold.runs = run_cache::LaneRuns::default();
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
        (runs, lead, false)
    } else {
        fold.clear();
        match fold.runs.advance(history, grouping, window) {
            Ok(()) => (Vec::new(), Vec::new(), true),
            Err(runs) => (depth_runs(runs), Vec::new(), false),
        }
    };
    let x = |time_ms: i64| {
        timeline
            .locate_in_lane_clamped(time_ms)
            .map(|position| position.normalized)
    };
    let mut rows = PriceRows::new(grouping, prices);
    // The lead keeps its x clamped to the opening and carries its span on
    // the lane's own clock, which runs on below zero there.
    let window_ms = (lane_end_ms - lane_start_ms).max(1) as f64;
    let fraction = |time_ms: i64| (time_ms - lane_start_ms) as f64 / window_ms;
    // A run's bands, each with the instant it begins and its part: the
    // observed stretch, then the carried one. Only an open level reaches
    // past the last confirmation, and only when the book is carried.
    let bands = |depth: &DepthRun, in_lead: bool, rows: &mut PriceRows| {
        let run = &depth.run;
        let mut bands = Vec::new();
        let Some((y0, y1)) = rows.get(run.price_bucket) else {
            return bands;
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
                    x0,
                    x1,
                    y0,
                    y1,
                    carried,
                    time_averaged: depth.time_averaged,
                    current_book: false,
                    lead_span,
                };
                bands.push((from_ms, part, draft));
            }
        }
        bands
    };
    // Current rows read the authoritative synchronized book, not the churn-tolerant
    // RLE history. With averaging they fill the lane from the confirmation to the
    // live edge; without it they claim no lane time and stand at the edge for the
    // forward preview alone. They are never carried.
    let source = (averaging || config.live_lane.forward_book_preview)
        .then(|| current_source(history, lane_end_ms))
        .flatten();
    let mut current = Vec::new();
    if let Some((generation, source)) = source
        && let Some(x1) = x(lane_end_ms)
        && let Some(x0) = if averaging {
            x(source.event_ms)
        } else {
            Some(x1)
        }
    {
        let read = fold
            .current
            .read(history, (generation, source), prices, grouping);
        for &((side, price_bucket), quantity) in read {
            if let Some((y0, y1)) = rows.get(price_bucket) {
                current.push(DraftCell {
                    generation,
                    side,
                    price_bucket,
                    quantity,
                    x0,
                    x1,
                    y0,
                    y1,
                    carried: false,
                    time_averaged: false,
                    current_book: true,
                    lead_span: None,
                });
            }
        }
    }
    // Past the cap, the held runs are placed only where the cap keeps them.
    let mut capped = None;
    if held {
        let width = grouping.bucket_width;
        let mut fresh = Vec::new();
        for run in depth_runs(fold.runs.runs(window, width, true)) {
            let tie = |part| {
                (
                    0,
                    run.run.start_ms,
                    run.run.end_ms,
                    run.run.side == BookSide::Ask,
                    part,
                )
            };
            for (from_ms, part, draft) in bands(&run, false, &mut rows) {
                fresh.push((tie(part), from_ms, draft));
            }
        }
        for (position, draft) in current.iter().enumerate() {
            fresh.push(((1, 0, 0, false, position), lane_end_ms, draft.clone()));
        }
        let cut = lane_cap::LaneCut {
            window,
            width,
            timeline,
            cap: config.max_visible_cells,
        };
        if config.show_liquidity && !fold.places_every_run() {
            capped = lane_cap::select(&fold.runs, &cut, &mut rows, fresh);
        }
        if capped.is_none() {
            runs = depth_runs(fold.runs.runs(window, width, false));
        }
    }
    let (drafts, capped_out, mut lead_drafts) = match capped {
        Some((kept, dropped)) => (kept, dropped, Vec::new()),
        None => {
            let mut drafts = Vec::with_capacity(runs.len() + current.len());
            for run in &runs {
                drafts.extend(bands(run, false, &mut rows).into_iter().map(|band| band.2));
            }
            let lead_drafts: Vec<DraftCell> = lead
                .iter()
                .flat_map(|run| bands(run, true, &mut rows))
                .map(|band| band.2)
                .collect();
            drafts.extend(current);
            (drafts, 0, lead_drafts)
        }
    };
    let key = HeatKey {
        reference,
        scale,
        multiple: grouping.multiple,
    };
    let (mut cells, mut dropped) = finish_with_priority(drafts, key, config, averaging);
    dropped += capped_out;
    // The lead only takes what the lane left of the cap, newest first: it
    // never displaces a band of the lane's own window.
    let lead_end = |draft: &DraftCell| draft.lead_span.map_or(f64::NEG_INFINITY, |span| span.1);
    lead_drafts.sort_by(|a, b| lead_end(b).total_cmp(&lead_end(a)));
    let room = config.max_visible_cells.saturating_sub(cells.len());
    dropped += lead_drafts.len().saturating_sub(room);
    lead_drafts.truncate(room);
    cells.extend(finish_with_priority(lead_drafts, key, config, false).0);
    (cells, dropped, source.map(|(_, source)| source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HeatmapConfig;
    use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

    fn history() -> LiquidityHistory {
        let mut history = LiquidityHistory::new(HeatmapConfig::default());
        history
            .install_snapshot(
                1_000,
                1,
                BookSnapshot::new(
                    10,
                    vec![BookLevel::new(Decimal::from(95), Decimal::from(5)).unwrap()],
                    Vec::new(),
                    BookCoverage::Limited {
                        levels_per_side: 10,
                    },
                ),
            )
            .unwrap();
        history
    }

    #[test]
    fn a_confirming_book_is_carried_to_the_edge() {
        let history = history();
        assert_eq!(
            book_carry(&history, 1_000 + BOOK_CARRY_MAX_MS),
            Some(BookCarry {
                from_ms: 1_000,
                until_ms: 1_000 + BOOK_CARRY_MAX_MS
            })
        );
    }

    #[test]
    fn nothing_is_carried_past_the_bound_or_onto_the_confirmation() {
        let history = history();
        assert_eq!(book_carry(&history, 1_001 + BOOK_CARRY_MAX_MS), None);
        assert_eq!(book_carry(&history, 1_000), None, "nothing to carry");
        assert_eq!(book_carry(&history, 900), None, "an edge behind the book");
    }

    #[test]
    fn nothing_is_carried_across_a_gap_or_before_a_book() {
        let mut history = history();
        history
            .apply_delta(1_050, &BookDelta::new(11, 11, Vec::new(), Vec::new()))
            .unwrap();
        history.mark_gap(1_100, "transport_closed").unwrap();
        assert_eq!(book_carry(&history, 1_150), None, "a gap ends the book");
        let empty = LiquidityHistory::new(HeatmapConfig::default());
        assert_eq!(book_carry(&empty, 1_150), None, "no book yet");
    }
}
