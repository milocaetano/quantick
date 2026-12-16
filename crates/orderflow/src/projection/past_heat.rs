//! The book beside a tape held at a past instant.
//!
//! A past tape reads the runs the history kept for its own blocks, cut by the
//! live frame's rules ([`super::heat_cells`]) and coloured against its own
//! book, and places them on the tape's clock when drawn: a drag re-reads
//! nothing.

use std::sync::Arc;

use rust_decimal::Decimal;

use super::bbo_lines::{BboLine, StepPoint};
use super::heat_cells::{
    DraftCell, HeatKey, book_gaps, bucket_rows, finish_cells, liquidity_reference,
};
use super::model::{
    BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BOOK_NOT_CURRENT, BOOK_PENDING, GapPrimitive,
    HISTORY_EVICTED, HeatmapCell, HeatmapProjection, PriceWindow,
};
use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
use crate::history::LiquidityHistory;

/// The recorded book over a past tape's blocks. Horizontal positions are
/// fractions of `[from_ms, until_ms]`, not chart positions: see
/// [`placed`](Self::placed).
#[derive(Debug, Clone, PartialEq)]
pub struct PastHeat {
    /// Half-open stretch of market time the bands were cut from, including
    /// [`lead_ms`](Self::lead_ms) beyond each side of the blocks.
    pub from_ms: i64,
    pub until_ms: i64,
    /// Market time read beyond each side of the tape's window, for the insets
    /// ([`TapeHorizontalGeometry::lead_share`](super::TapeHorizontalGeometry::lead_share));
    /// zero for a tape whose book does not share the dots' clock.
    pub lead_ms: i64,
    /// Whether that lead stopped at its cap; farther out is a
    /// [`BOOK_BEYOND_LEAD`] gap.
    pub lead_capped: bool,
    /// Where the recorded book ended when the bands were cut: past it the
    /// trail is [`BOOK_NOT_CURRENT`] until a re-read.
    pub recorded_until_ms: i64,
    /// The price window the bands' `y` were normalized on.
    pub prices: PriceWindow,
    /// The quantity a band reads full against, from this book alone, so the
    /// live book never recolours a held past.
    pub liquidity_reference: Decimal,
    pub effective_grouping: EffectiveGrouping,
    /// Resting runs; `x` in `[0, 1]` over `[from_ms, until_ms]`.
    pub cells: Vec<HeatmapCell>,
    /// Where no book was recorded; `x` likewise.
    pub gaps: Vec<GapPrimitive>,
    /// The best bid and ask over the blocks, in market time and price
    /// ([`super::past_bbo_lines`]).
    pub bbo_lines: Vec<BboLine<StepPoint>>,
}

impl PastHeat {
    /// Nothing to draw: the tape's map is off, or the history holds no book.
    #[must_use]
    pub fn empty(
        from_ms: i64,
        until_ms: i64,
        prices: PriceWindow,
        effective_grouping: EffectiveGrouping,
    ) -> Self {
        Self {
            from_ms,
            until_ms,
            lead_ms: 0,
            lead_capped: false,
            recorded_until_ms: until_ms,
            prices,
            liquidity_reference: Decimal::ZERO,
            effective_grouping,
            cells: Vec::new(),
            gaps: Vec::new(),
            bbo_lines: Vec::new(),
        }
    }

    /// Whether these bands still answer for `prices`, `grouping` and a lead
    /// of `(lead_ms, capped)` over `history`, including no book recorded since
    /// a read that ended short. A longer lead than asked still answers, so a
    /// divider drag re-reads nothing.
    #[must_use]
    pub fn fits(
        &self,
        history: &LiquidityHistory,
        prices: PriceWindow,
        grouping: EffectiveGrouping,
        (lead_ms, capped): (i64, bool),
    ) -> bool {
        let recorded = self.recorded_until_ms >= self.until_ms
            || history
                .latest_book_ms()
                .is_none_or(|latest| latest <= self.recorded_until_ms);
        self.prices == prices
            && self.effective_grouping == grouping
            && self.lead_ms >= lead_ms
            && self.lead_capped == capped
            && recorded
    }

    /// The bands on a frame of `slot_count` regions whose last region is the
    /// tape, showing the `window_ms` of market time that ends at `end_ms`:
    /// clipped to that window, and to nothing else. A stretch of the window
    /// these blocks do not reach — a drag outran them — is a
    /// [`BOOK_PENDING`] gap, never an empty book.
    ///
    /// Every `x` is at or right of the lane's opening: the caller places them
    /// on the tape alone, the divider included. What the bands hold beyond
    /// the window, up to [`lead_ms`](Self::lead_ms) a side, is placed on the
    /// dots' clock in the tape's insets ([`HeatmapCell::lead_span`]); a lead
    /// cut at its cap leaves the inset farther out a [`BOOK_BEYOND_LEAD`] gap.
    #[must_use]
    pub fn placed(&self, end_ms: i64, window_ms: i64, slot_count: usize) -> HeatmapProjection {
        let mut projection = HeatmapProjection::empty(true, self.effective_grouping);
        projection.liquidity_reference = self.liquidity_reference;
        let Some(place) = Placement::new(
            (self.from_ms, self.until_ms),
            (end_ms, window_ms),
            self.lead_ms,
            slot_count,
        ) else {
            return projection;
        };
        projection.cells = Arc::new(
            self.cells
                .iter()
                .flat_map(|cell| {
                    place.pieces(place.unit(cell.x0), place.unit(cell.x1)).map(
                        move |(x0, x1, lead_span)| HeatmapCell {
                            x0,
                            x1,
                            lead_span,
                            ..cell.clone()
                        },
                    )
                })
                .collect(),
        );
        let mut gaps: Vec<GapPrimitive> = self
            .gaps
            .iter()
            .flat_map(|gap| {
                place.pieces(place.unit(gap.x0), place.unit(gap.x1)).map(
                    move |(x0, x1, lead_span)| GapPrimitive {
                        x0,
                        x1,
                        lead_span,
                        ..gap.clone()
                    },
                )
            })
            .collect();
        let start_ms = end_ms.saturating_sub(window_ms.max(1));
        projection.bbo_lines = Arc::new(
            self.bbo_lines
                .iter()
                .filter_map(|line| {
                    line.clipped(start_ms, end_ms)?.map(|&(time_ms, price)| {
                        Some([place.at(time_ms as f64), self.prices.y_unclamped(price)?])
                    })
                })
                .collect(),
        );
        let read_from = place.time_unit(self.from_ms.min(end_ms) as f64);
        let read_until = place.time_unit(self.until_ms.max(self.from_ms) as f64);
        // The trail past the newest recorded book: no book was there to read.
        let recorded = place
            .time_unit(self.recorded_until_ms.max(self.from_ms) as f64)
            .max(1.0)
            .min(read_until);
        for (from, to, reason) in [
            (f64::NEG_INFINITY, read_from, BOOK_PENDING),
            (recorded, read_until, BOOK_NOT_CURRENT),
            (read_until, f64::INFINITY, BOOK_PENDING),
        ] {
            gaps.extend(
                place
                    .pieces(from, to)
                    .map(|(x0, x1, lead_span)| GapPrimitive {
                        lead_span,
                        ..reason_gap(x0, x1, reason)
                    }),
            );
        }
        if self.lead_capped {
            // Beyond the read: before capture on the left where the read
            // began before it, not current on the right past the newest book.
            let before_read = self
                .gaps
                .iter()
                .filter(|gap| gap.precedes_capture() && gap.x0 <= 0.0)
                // The reason nearest the read, where the stretch beyond it begins.
                .max_by(|a, b| a.x1.total_cmp(&b.x1))
                .map(|gap| {
                    if gap.reason == HISTORY_EVICTED {
                        HISTORY_EVICTED
                    } else {
                        BEFORE_CAPTURE
                    }
                });
            let lane_end = place.lane_x0 + place.lane_width;
            for (from, to, x, reason) in [
                (
                    f64::NEG_INFINITY,
                    -place.lead,
                    place.lane_x0,
                    before_read.unwrap_or(BOOK_BEYOND_LEAD),
                ),
                (
                    1.0 + place.lead,
                    f64::INFINITY,
                    lane_end,
                    if self.recorded_until_ms < self.until_ms {
                        BOOK_NOT_CURRENT
                    } else {
                        BOOK_BEYOND_LEAD
                    },
                ),
            ] {
                gaps.push(GapPrimitive {
                    lead_span: Some((from, to)),
                    ..reason_gap(x, x, reason)
                });
            }
        }
        gaps.sort_by(|a, b| a.x0.total_cmp(&b.x0).then_with(|| a.x1.total_cmp(&b.x1)));
        projection.gaps = Arc::new(gaps);
        projection
    }
}

/// [`PastHeat::placed`], cached until its book or its clock moves.
#[derive(Debug, Default)]
pub struct PlacedPastHeat {
    held: Option<(PlacedKey, Arc<HeatmapProjection>)>,
}

type PlacedKey = (Option<Arc<PastHeat>>, (i64, i64, usize));

impl PlacedPastHeat {
    /// `heat` placed on `clock` (`(end_ms, window_ms, slot_count)`), re-placed
    /// only when one changed. With no book yet the whole held window is
    /// [`BOOK_PENDING`] on `grouping`.
    pub fn place(
        &mut self,
        heat: Option<&Arc<PastHeat>>,
        clock: (i64, i64, usize),
        grouping: EffectiveGrouping,
    ) -> Arc<HeatmapProjection> {
        if let Some(((held, at), placed)) = &self.held
            && *at == clock
            && match (held, heat) {
                (Some(held), Some(heat)) => Arc::ptr_eq(held, heat),
                (None, None) => true,
                _ => false,
            }
        {
            return Arc::clone(placed);
        }
        let (end_ms, window_ms, slot_count) = clock;
        let placed = Arc::new(match heat {
            Some(heat) => heat.placed(end_ms, window_ms, slot_count),
            None => {
                let mut unread = HeatmapProjection::empty(true, grouping);
                if let Some(place) =
                    Placement::new((end_ms, end_ms), (end_ms, window_ms), 0, slot_count)
                {
                    let lane = (place.lane_x0, place.lane_x0 + place.lane_width);
                    unread.gaps = Arc::new(vec![reason_gap(lane.0, lane.1, BOOK_PENDING)]);
                }
                unread
            }
        });
        self.held = Some(((heat.cloned(), clock), Arc::clone(&placed)));
        placed
    }
}

struct Placement {
    from_ms: f64,
    span_ms: f64,
    window_start_ms: f64,
    window_ms: f64,
    /// [`PastHeat::lead_ms`] in windows.
    lead: f64,
    lane_x0: f64,
    lane_width: f64,
}

/// One placed piece: frame `x0`, `x1`, and its span on the dots' clock when
/// it lies in an inset ([`HeatmapCell::lead_span`]).
type Piece = (f64, f64, Option<(f64, f64)>);

impl Placement {
    fn new(
        (from_ms, until_ms): (i64, i64),
        (end_ms, window_ms): (i64, i64),
        lead_ms: i64,
        slot_count: usize,
    ) -> Option<Self> {
        let (span_ms, window_ms) = (until_ms - from_ms, window_ms.max(1));
        (slot_count >= 1 && span_ms >= 0).then(|| {
            let regions = slot_count as f64;
            Self {
                from_ms: from_ms as f64,
                span_ms: span_ms as f64,
                window_start_ms: end_ms.saturating_sub(window_ms) as f64,
                window_ms: window_ms as f64,
                lead: lead_ms.max(0) as f64 / window_ms as f64,
                lane_x0: (regions - 1.0) / regions,
                lane_width: 1.0 / regions,
            }
        })
    }

    /// Where `time_ms` sits on the window, unclamped: 0 at its start, 1 at its end.
    fn time_unit(&self, time_ms: f64) -> f64 {
        (time_ms - self.window_start_ms) / self.window_ms
    }

    /// Where `time_ms` lands on the lane, clamped to the window.
    fn at(&self, time_ms: f64) -> f64 {
        self.lane_x0 + self.time_unit(time_ms).clamp(0.0, 1.0) * self.lane_width
    }

    /// [`Self::time_unit`] of a fraction of the blocks.
    fn unit(&self, x: f64) -> f64 {
        self.time_unit(self.from_ms + x * self.span_ms)
    }

    /// The window units `[u0, u1]` cut into lead, window and trail, each only
    /// where it is not empty.
    fn pieces(&self, u0: f64, u1: f64) -> impl Iterator<Item = Piece> + '_ {
        let lane_end = self.lane_x0 + self.lane_width;
        [
            (-self.lead, 0.0, Some(self.lane_x0)),
            (0.0, 1.0, None),
            (1.0, 1.0 + self.lead, Some(lane_end)),
        ]
        .into_iter()
        .filter_map(move |(low, high, inset)| {
            let (from, to) = (u0.max(low), u1.min(high));
            (to > from).then_some(match inset {
                Some(x) => (x, x, Some((from, to))),
                None => (
                    self.lane_x0 + from * self.lane_width,
                    self.lane_x0 + to * self.lane_width,
                    None,
                ),
            })
        })
    }
}

/// Read the book kept over `[from_ms, until_ms)` plus `lead`'s milliseconds a
/// side ([`PastHeat::lead_ms`]), as the live frame does ([`super::heat_cells`]).
/// The blocks alone set the colour reference and keep the whole cell cap; the
/// inset bands take their own cap, past which are [`BOOK_BEYOND_LEAD`] gaps.
/// A read before the retained book is marked before capture.
#[must_use]
pub fn project_past_heat(
    history: &LiquidityHistory,
    (blocks_from_ms, blocks_until_ms): (i64, i64),
    (lead_ms, lead_capped): (i64, bool),
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> PastHeat {
    let lead_ms = lead_ms.max(0);
    let (from_ms, until_ms) = (
        blocks_from_ms.saturating_sub(lead_ms),
        blocks_until_ms.saturating_add(lead_ms),
    );
    let mut heat = PastHeat::empty(from_ms, until_ms, prices, grouping);
    (heat.lead_ms, heat.lead_capped) = (lead_ms, lead_capped);
    heat.bbo_lines = super::past_bbo_lines(history, from_ms, until_ms);
    let config = history.config();
    let span_ms = until_ms - from_ms;
    if !config.lane_depth_drawn() || span_ms <= 0 {
        return heat;
    }
    // A held tape near NOW re-reads its trail as the book arrives
    // ([`PastHeat::fits`]).
    heat.recorded_until_ms = history
        .latest_book_ms()
        .map_or(from_ms, |latest| latest.clamp(from_ms, until_ms));
    let fraction =
        |time_ms: i64| (time_ms.clamp(from_ms, until_ms) - from_ms) as f64 / span_ms as f64;
    let retained_ms = history.retention_start_ms();
    let start_ms = retained_ms.map_or(from_ms, |retained| retained.max(from_ms));
    let grouped = sweep_grouped_runs(
        history.runs_intersecting(start_ms, until_ms),
        history.coverage_segments(),
        grouping,
        GroupingWindow {
            start_ms,
            end_ms: until_ms,
            open_run_end_ms: history.latest_book_ms().unwrap_or(until_ms),
            price_low: prices.low,
            price_high: prices.high,
        },
    );
    let (blocks_x0, blocks_x1) = (fraction(blocks_from_ms), fraction(blocks_until_ms));
    let mut blocks = Vec::with_capacity(grouped.runs.len());
    let mut beside = Vec::new();
    for run in &grouped.runs {
        let Some((y0, y1)) = bucket_rows(run.price_bucket, grouping, prices) else {
            continue;
        };
        let (x0, x1) = (fraction(run.start_ms), fraction(run.end_ms));
        // Cut where the blocks begin and end, so each piece is ranked with
        // the part of the tape it is drawn in.
        for (low, high, inside) in [
            (f64::NEG_INFINITY, blocks_x0, false),
            (blocks_x0, blocks_x1, true),
            (blocks_x1, f64::INFINITY, false),
        ] {
            let (x0, x1) = (x0.max(low), x1.min(high));
            if x1 <= x0 {
                continue;
            }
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
                blocks.push(draft);
            } else {
                beside.push(draft);
            }
        }
    }
    heat.liquidity_reference =
        liquidity_reference(config, blocks.iter().map(|draft| draft.quantity));
    let key = HeatKey {
        reference: heat.liquidity_reference,
        scales: Some(history),
        row_levels: super::heat_cells::row_levels(config, grouping),
    };
    (heat.cells, _) = finish_cells(blocks, key, config);
    // The insets take a budget of their own, nearest the window first; past
    // the budget is a labelled gap, never a dark strip.
    let distance = |draft: &DraftCell| (blocks_x0 - draft.x1).max(draft.x0 - blocks_x1);
    beside.sort_by(|a, b| distance(a).total_cmp(&distance(b)));
    let budget = config.max_visible_cells;
    let unread = (budget > 0 && beside.len() > budget).then(|| {
        let reach = distance(&beside[budget]);
        beside.retain(|draft| distance(draft) < reach);
        reach
    });
    heat.cells.extend(finish_cells(beside, key, config).0);
    if config.show_gaps {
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
    heat
}

/// A stretch of the tape, `[x0, x1]`, with no book read for `reason`.
fn reason_gap(x0: f64, x1: f64, reason: &str) -> GapPrimitive {
    GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1,
        reason: reason.to_owned(),
        lead_span: None,
    }
}
