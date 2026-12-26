//! The book beside a tape held at a past instant.
//!
//! A past tape reads the runs the history kept for its own blocks, cut by the
//! live frame's rules ([`crate::projection::heat_cells`]) and coloured against its own
//! book, and places them on the tape's clock when drawn: a drag re-reads
//! nothing.

use std::sync::Arc;

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive;

use crate::LiquidityHistory;
use crate::grouping::EffectiveGrouping;
use crate::heat_profile::HeatProfile;
use crate::projection::MarketTransform;
use crate::projection::bbo_lines::{BboLine, StepPoint};
use crate::projection::model::{
    BEFORE_CAPTURE, BOOK_BEYOND_LEAD, BOOK_NOT_CURRENT, BOOK_PENDING, GapPrimitive,
    HISTORY_EVICTED, HeatmapCell, HeatmapProjection, PriceWindow,
};

/// Book spans a held book's edge bands are carried past what was read
/// ([`PastHeat::edge_carry`]): any drag or zoom one worker read outruns.
const EDGE_CARRY_SPANS: f64 = 1_000.0;
/// How near a band must end to the read's edge to be carried past it.
const EDGE_EPSILON: f64 = 1e-9;
/// Frames the book a new read replaces fades out over: about 150 ms at 60
/// frames a second, counted by frame so the fade reads no clock.
pub const HELD_CROSSFADE_FRAMES: u32 = 9;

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
    /// ([`TapeHorizontalGeometry::lead_share`](crate::projection::TapeHorizontalGeometry::lead_share));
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
    pub effective_grouping: EffectiveGrouping,
    /// The heat profile the bands were ranked in
    /// ([`HeatmapProjection::heat_profile`]).
    pub heat_profile: Option<HeatProfile>,
    /// What its runs were merged in ([`HeatmapProjection::heat_column_ms`]).
    pub column_ms: Option<i64>,
    /// Resting runs; `x` in `[0, 1]` over `[from_ms, until_ms]`.
    pub cells: Vec<HeatmapCell>,
    /// Where no book was recorded; `x` likewise.
    pub gaps: Vec<GapPrimitive>,
    /// The best bid and ask over the blocks, in market time and price
    /// ([`crate::projection::past_bbo_lines`]).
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
            effective_grouping,
            heat_profile: None,
            column_ms: None,
            cells: Vec::new(),
            gaps: Vec::new(),
            bbo_lines: Vec::new(),
        }
    }

    /// The projection these bands are placed in, empty.
    fn blank(&self) -> HeatmapProjection {
        HeatmapProjection {
            heat_profile: self.heat_profile,
            heat_column_ms: self.column_ms,
            ..HeatmapProjection::empty(true, self.effective_grouping)
        }
    }

    /// The live lane's bands, gaps and best-price lines as a past book over the market time
    /// its lane was placed on ([`HeatmapProjection::lane_ms`]), for the tape
    /// held out of live to carry until the worker reads its own: the cells
    /// keep the colour they were drawn with. Inset cells and the current
    /// book's preview are left out.
    /// `None` for a frame with no lane clock or price window.
    #[must_use]
    pub fn from_live_lane(projection: &HeatmapProjection, slot_count: usize) -> Option<Self> {
        let (from_ms, until_ms) = projection.lane_ms.filter(|(from, until)| until > from)?;
        let prices = projection.price_window?;
        let regions = slot_count.max(1) as f64;
        let (lane_x0, lane_width) = ((regions - 1.0) / regions, 1.0 / regions);
        let unit = |x: f64| ((x - lane_x0) / lane_width).clamp(0.0, 1.0);
        let in_lane = |x0: f64, x1: f64| x1 > lane_x0 && x1 > x0;
        let mut heat = Self::empty(from_ms, until_ms, prices, projection.effective_grouping);
        heat.heat_profile = projection.heat_profile;
        heat.column_ms = projection.heat_column_ms;
        heat.cells = (projection.cells.iter())
            .filter(|cell| !cell.current_book && cell.lead_span.is_none())
            .filter(|cell| in_lane(cell.x0, cell.x1))
            .map(|cell| HeatmapCell {
                x0: unit(cell.x0),
                x1: unit(cell.x1),
                ..cell.clone()
            })
            .collect();
        heat.gaps = (projection.gaps.iter())
            .filter(|gap| gap.lead_span.is_none() && in_lane(gap.x0, gap.x1))
            .map(|gap| GapPrimitive {
                x0: unit(gap.x0),
                x1: unit(gap.x1),
                ..gap.clone()
            })
            .collect();
        // Back in market time and price, as a read past book holds them.
        let step = |&[x, y]: &[f64; 2]| {
            let time_ms = from_ms + (unit(x) * (until_ms - from_ms) as f64).round() as i64;
            let below_high = Decimal::from_f64(y)? * (prices.high - prices.low);
            Some((time_ms, prices.high - below_high))
        };
        heat.bbo_lines = (projection.bbo_lines.iter())
            .filter_map(|line| line.map(step))
            .collect();
        Some(heat)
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
            && self.heat_profile == Some(history.config().heat_profile)
            && self.lead_ms >= lead_ms
            && self.lead_capped == capped
            && recorded
    }

    /// The bands on a frame of `slot_count` regions whose last region is the
    /// tape, showing the `window_ms` of market time that ends at `end_ms`:
    /// clipped to that window, and to nothing else. A stretch of the window
    /// these blocks do not reach — a drag outran them — shows their edge
    /// bands carried ([`Self::edge_carry`]), never a pending band.
    ///
    /// Every `x` is at or right of the lane's opening: the caller places them
    /// on the tape alone, the divider included. What the bands hold beyond
    /// the window, up to [`lead_ms`](Self::lead_ms) a side, is placed on the
    /// dots' clock in the tape's insets ([`HeatmapCell::lead_span`]); a lead
    /// cut at its cap leaves the inset farther out a [`BOOK_BEYOND_LEAD`] gap.
    #[must_use]
    pub fn placed(&self, end_ms: i64, window_ms: i64, slot_count: usize) -> HeatmapProjection {
        let mut projection = self.blank();
        let Some(place) = Placement::new(
            (self.from_ms, self.until_ms),
            (end_ms, window_ms),
            (self.lead_ms, None),
            slot_count,
        ) else {
            return projection;
        };
        projection.cells = Arc::new(
            (self.cells.iter().map(std::borrow::Cow::Borrowed))
                .chain(self.edge_carry().map(std::borrow::Cow::Owned))
                .flat_map(|cell| {
                    place.pieces(place.unit(cell.x0), place.unit(cell.x1)).map(
                        move |(x0, x1, lead_span)| HeatmapCell {
                            x0,
                            x1,
                            lead_span,
                            ..cell.as_ref().clone()
                        },
                    )
                })
                .collect(),
        );
        self.lines_and_gaps(&mut projection, &place, (end_ms, window_ms));
        projection
    }

    /// The reason no book stands before these bands: they open on a stretch
    /// before capture or past retention. `None` when the book read reaches
    /// their left edge.
    fn before_read(&self) -> Option<&'static str> {
        self.gaps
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
            })
    }

    /// The bands at these blocks' edges carried past them, [`EDGE_CARRY_SPANS`]
    /// a side, as the book stood there ([`HeatmapCell::carried_over`]). A held tape dragged or zoomed
    /// past what the worker read shows the book it last saw there until the
    /// reply lands, never a pending band. None on the left before capture or
    /// past retention, nor past a right edge not current: no book is there.
    fn edge_carry(&self) -> impl Iterator<Item = HeatmapCell> + '_ {
        let left = self.before_read().is_none();
        let right = self.current();
        self.cells.iter().flat_map(move |cell| {
            let before = (left && cell.x0 <= EDGE_EPSILON)
                .then(|| cell.carried_over((-EDGE_CARRY_SPANS, 0.0)));
            let after = (right && cell.x1 >= 1.0 - EDGE_EPSILON)
                .then(|| cell.carried_over((1.0, 1.0 + EDGE_CARRY_SPANS)));
            before.into_iter().chain(after)
        })
    }

    /// Whether these blocks end no later than the newest book recorded.
    fn current(&self) -> bool {
        self.recorded_until_ms >= self.until_ms
    }

    /// Why no band shows before and after these blocks; `None` where one is
    /// carried ([`Self::edge_carry`]). With none at the edge to carry, a hole
    /// in the record or a row cap, the stretch is [`BOOK_PENDING`]: bare
    /// canvas would read as an empty book.
    fn past_edges(&self) -> (Option<&'static str>, Option<&'static str>) {
        let carried = |at_edge: fn(&HeatmapCell) -> bool| self.cells.iter().any(at_edge);
        let unread = |carried: bool| (!carried).then_some(BOOK_PENDING);
        (
            self.before_read()
                .or_else(|| unread(carried(|cell| cell.x0 <= EDGE_EPSILON))),
            if self.current() {
                unread(carried(|cell| cell.x1 >= 1.0 - EDGE_EPSILON))
            } else {
                Some(BOOK_NOT_CURRENT)
            },
        )
    }

    /// Lane fractions of a window of `window_ms` these bands paint in: past
    /// the window, both insets to the pane's edge, or as far as the read's
    /// lead when it stopped at its cap.
    fn painted_span(&self, window_ms: i64) -> (f64, f64) {
        let lead = if self.lead_capped {
            self.lead_ms.max(0) as f64 / window_ms.max(1) as f64
        } else {
            f64::INFINITY
        };
        (-lead, 1.0 + lead)
    }

    /// These bands with `older`'s beside them where `older` was read and these
    /// were not, up to one span of these a side: the book a held tape drew
    /// stays drawn while the reply read for another stretch arrives. `None`
    /// when `older` adds nothing: another grouping, rows or heat profile, a stretch apart
    /// from these, or nothing outside them; never past a right edge these
    /// mark not current.
    fn beside(&self, older: &Self) -> Option<Self> {
        let alike = older.effective_grouping == self.effective_grouping
            && older.prices == self.prices
            && older.heat_profile == self.heat_profile;
        if !alike || older.from_ms > self.until_ms || older.until_ms < self.from_ms {
            return None;
        }
        let span = (self.until_ms - self.from_ms).max(1);
        let from_ms = older.from_ms.max(self.from_ms - span).min(self.from_ms);
        let current = self.recorded_until_ms >= self.until_ms;
        let until_ms = (older.until_ms.min(self.until_ms + span))
            .max(self.until_ms)
            .min(if current { i64::MAX } else { self.until_ms });
        if (from_ms, until_ms) == (self.from_ms, self.until_ms) {
            return None;
        }
        let total = (until_ms - from_ms) as f64;
        let onto = |time_ms: f64| (time_ms - from_ms as f64) / total;
        let at =
            |heat: &Self, x: f64| heat.from_ms as f64 + x * (heat.until_ms - heat.from_ms) as f64;
        let own = |x0: f64, x1: f64| [(onto(at(self, x0)), onto(at(self, x1)))];
        let outside = [(from_ms, self.from_ms), (self.until_ms, until_ms)];
        let kept = |x0: f64, x1: f64| {
            let (t0, t1) = (at(older, x0), at(older, x1));
            outside.into_iter().filter_map(move |(from, to)| {
                let (t0, t1) = (t0.max(from as f64), t1.min(to as f64));
                (t1 > t0).then(|| (onto(t0), onto(t1)))
            })
        };
        let cells = (self.cells.iter())
            .flat_map(|cell| own(cell.x0, cell.x1).map(|span| (cell, span)))
            .chain(
                (older.cells.iter())
                    .flat_map(|cell| kept(cell.x0, cell.x1).map(move |span| (cell, span))),
            )
            .map(|(cell, (x0, x1))| HeatmapCell {
                x0,
                x1,
                ..cell.clone()
            })
            .collect();
        let gaps = (self.gaps.iter())
            .flat_map(|gap| own(gap.x0, gap.x1).map(|span| (gap, span)))
            .chain(
                (older.gaps.iter())
                    .flat_map(|gap| kept(gap.x0, gap.x1).map(move |span| (gap, span))),
            )
            .map(|(gap, (x0, x1))| GapPrimitive {
                x0,
                x1,
                ..gap.clone()
            })
            .collect();
        let older_lines = (older.bbo_lines.iter()).flat_map(|line| {
            outside
                .into_iter()
                .filter_map(|(from, to)| line.clipped(from, to))
        });
        Some(Self {
            from_ms,
            until_ms,
            lead_ms: self.lead_ms,
            lead_capped: self.lead_capped,
            // Past these, the trail is as current as `older` read it.
            recorded_until_ms: if until_ms > self.until_ms {
                older.recorded_until_ms.max(self.until_ms)
            } else {
                self.recorded_until_ms
            },
            prices: self.prices,
            effective_grouping: self.effective_grouping,
            heat_profile: self.heat_profile,
            column_ms: self.column_ms.max(older.column_ms),
            cells,
            gaps,
            bbo_lines: self.bbo_lines.iter().cloned().chain(older_lines).collect(),
        })
    }

    /// The clock these bands are placed on once, for a window of
    /// `window_ms`: lane fractions from [`from_ms`](Self::from_ms), the
    /// oldest instant read, so every band reads at or right of the opening.
    fn reference(&self, window_ms: i64) -> (i64, i64) {
        (self.from_ms, self.from_ms.saturating_add(window_ms.max(1)))
    }

    /// Every band placed on the [`reference`](Self::reference) clock for a
    /// window of `window_ms` on a frame of `slot_count` regions, whole: its
    /// span as lane fractions ([`HeatmapCell::lead_span`]) and `x` unclamped
    /// on that span. No pan moves them; the painter's shift
    /// ([`MarketTransform::held`]) does, cutting each to the lead read.
    fn reference_cells(&self, window_ms: i64, slot_count: usize) -> Vec<HeatmapCell> {
        let edges: Vec<_> = self.edge_carry().collect();
        self.on_reference(self.cells.iter().chain(&edges), window_ms, slot_count)
    }

    /// `cells`, fractions of these blocks, placed as [`Self::reference_cells`] places them.
    fn on_reference<'c>(
        &self,
        cells: impl Iterator<Item = &'c HeatmapCell>,
        window_ms: i64,
        slot_count: usize,
    ) -> Vec<HeatmapCell> {
        let regions = slot_count.max(1) as f64;
        let (lane_x0, lane_width) = ((regions - 1.0) / regions, 1.0 / regions);
        let unit = (self.until_ms - self.from_ms) as f64 / window_ms.max(1) as f64;
        cells
            .map(|cell| {
                let span = (cell.x0 * unit, cell.x1 * unit);
                HeatmapCell {
                    x0: lane_x0 + span.0 * lane_width,
                    x1: lane_x0 + span.1 * lane_width,
                    lead_span: Some(span),
                    ..cell.clone()
                }
            })
            .collect()
    }

    /// `projection`'s best-price lines and gaps for the window of
    /// `window_ms` ending at `end_ms`, on `place`'s clock.
    fn lines_and_gaps(
        &self,
        projection: &mut HeatmapProjection,
        place: &Placement,
        (end_ms, window_ms): (i64, i64),
    ) {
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
        let (before, after) = self.past_edges();
        for (from, to, reason) in [
            (f64::NEG_INFINITY, read_from, before),
            (recorded, read_until, Some(BOOK_NOT_CURRENT)),
            (read_until, f64::INFINITY, after),
        ] {
            let Some(reason) = reason else {
                continue;
            };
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
            let before_read = self.before_read();
            for (from, to, edge, reason) in [
                (
                    f64::NEG_INFINITY,
                    -place.lead,
                    0.0,
                    before_read.unwrap_or(BOOK_BEYOND_LEAD),
                ),
                (
                    1.0 + place.lead,
                    f64::INFINITY,
                    1.0,
                    if self.recorded_until_ms < self.until_ms {
                        BOOK_NOT_CURRENT
                    } else {
                        BOOK_BEYOND_LEAD
                    },
                ),
            ] {
                let x = place.x(edge);
                gaps.push(GapPrimitive {
                    lead_span: Some(place.span(from, to)),
                    ..reason_gap(x, x, reason)
                });
            }
        }
        gaps.sort_by(|a, b| a.x0.total_cmp(&b.x0).then_with(|| a.x1.total_cmp(&b.x1)));
        projection.gaps = Arc::new(gaps);
    }
}

/// The held book on the clock painted now: its bands placed once on the
/// clock they were read on, and the shift onto this one.
#[derive(Debug, Clone)]
pub struct HeldHeat {
    /// Bands, gaps and lines on [`HeatmapProjection::lane_ms`], `y` on its
    /// [`HeatmapProjection::price_window`]: the rows the book was read on.
    pub projection: Arc<HeatmapProjection>,
    /// Onto the held tape's clock now ([`MarketTransform::held`]); the
    /// identity paints the projection where it is, as with no book read yet.
    pub transform: MarketTransform,
    /// The book a new read replaced, painted over this one while it fades
    /// out ([`HELD_CROSSFADE_FRAMES`]).
    pub fading: Option<Arc<FadingHeat>>,
}

/// The book a new read replaced on the clock painted now, and the share of
/// the change left to show.
#[derive(Debug, Clone)]
pub struct FadingHeat {
    /// Placed as [`HeldHeat`] places its own, no gap nor line. `regrouped`,
    /// the replaced bands, which fade out as the new ones, on other rows, fade
    /// in; else one full-height cell per stretch the read added, where the bands carried
    /// there were faint and the new ones come up from as faint: both painted
    /// would flash.
    pub heat: HeldHeat,
    /// In `(0, 1)`, falling by frame.
    pub weight: f32,
    pub regrouped: bool,
}

/// A replaced book fading out ([`HELD_CROSSFADE_FRAMES`]).
#[derive(Debug)]
struct Fade {
    book: Arc<PastHeat>,
    /// `None` when the new read is on other rows; else the fractions of
    /// `book` it reaches to.
    added: Option<(f64, f64)>,
    frames_left: u32,
    /// Its cells placed for `(window_ms, slot_count)`: a drag places none.
    placed: Option<((i64, usize), Arc<HeatmapProjection>)>,
}

/// [`PastHeat`]'s bands placed once per book and window, its gaps and lines
/// once per clock: a drag places no band.
#[derive(Debug, Default)]
pub struct PlacedPastHeat {
    cells: Option<ReferenceCells>,
    held: Option<(PlacedKey, HeldHeat)>,
    /// The newest book placed, with the bands of the books before it beside
    /// it ([`PastHeat::beside`]), carried onto a clock no book was read for yet.
    last: Option<Arc<PastHeat>>,
    /// The book [`Self::last`] was last widened for, so a book is joined once.
    joined: Option<Arc<PastHeat>>,
    fading: Option<Fade>,
    /// Bands read and placed since the pane opened, the carried edges not
    /// counted: a drag adds none.
    placed_cells: u64,
}

type PlacedKey = (Option<Arc<PastHeat>>, (i64, i64, usize), EffectiveGrouping);

/// The bands of one book on its reference clock, for `(window_ms,
/// slot_count)`.
type ReferenceCells = (Arc<PastHeat>, (i64, usize), Arc<Vec<HeatmapCell>>);

impl PlacedPastHeat {
    /// `heat` on `clock` (`(end_ms, window_ms, slot_count)`), its bands
    /// placed again only for another book, window or frame, its gaps and
    /// lines for another clock. A new book keeps the bands the last one drew
    /// beside it ([`PastHeat::beside`]): a reply read for another stretch
    /// never turns drawn bands back to pending, and the bands it replaces
    /// fade out over [`HELD_CROSSFADE_FRAMES`] frames. With no book for this
    /// clock the last one is carried onto it, on whatever rows it was read:
    /// a zoom squeezes the bands drawn until the worker reads its own; past
    /// what it read its edges are carried ([`PastHeat::edge_carry`]). With
    /// none ever, the whole held window is [`BOOK_PENDING`].
    pub fn place(
        &mut self,
        heat: Option<&Arc<PastHeat>>,
        clock: (i64, i64, usize),
        grouping: EffectiveGrouping,
    ) -> HeldHeat {
        if let Some(((held, at, on), placed)) = &self.held
            && self.fading.is_none()
            && (*at, *on) == (clock, grouping)
            && match (held, heat) {
                (Some(held), Some(heat)) => Arc::ptr_eq(held, heat),
                (None, None) => true,
                _ => false,
            }
        {
            return placed.clone();
        }
        let (end_ms, window_ms, slot_count) = clock;
        if let Some(heat) = heat
            && !self
                .joined
                .as_ref()
                .is_some_and(|joined| Arc::ptr_eq(joined, heat))
        {
            let beside = (self.last.as_deref()).and_then(|last| heat.beside(last));
            if let Some(last) = self.last.as_ref().filter(|_| self.held.is_some()) {
                // Same rows over the same stretch replace nothing drawn.
                let regrouped = last.effective_grouping != heat.effective_grouping
                    || last.heat_profile != heat.heat_profile;
                let widened = heat.from_ms < last.from_ms || heat.until_ms > last.until_ms;
                if regrouped || widened {
                    self.fading = Some(Fade {
                        book: Arc::clone(last),
                        added: (!regrouped).then(|| {
                            let span = (last.until_ms - last.from_ms).max(1) as f64;
                            let at = |time_ms: i64| (time_ms - last.from_ms) as f64 / span;
                            (at(heat.from_ms), at(heat.until_ms))
                        }),
                        frames_left: HELD_CROSSFADE_FRAMES,
                        placed: None,
                    });
                }
            }
            self.last = Some(beside.map_or_else(|| Arc::clone(heat), Arc::new));
            self.joined = Some(Arc::clone(heat));
        }
        let carried = self.last.clone();
        let placed = match carried.as_ref() {
            Some(heat) => HeldHeat {
                fading: self.fading_at(clock),
                ..self.held_at(heat, clock)
            },
            None => {
                let mut unread = HeatmapProjection::empty(true, grouping);
                if let Some(place) =
                    Placement::new((end_ms, end_ms), (end_ms, window_ms), (0, None), slot_count)
                {
                    let lane = (place.lane_x0, place.lane_x0 + place.lane_width);
                    unread.gaps = Arc::new(vec![reason_gap(lane.0, lane.1, BOOK_PENDING)]);
                }
                HeldHeat {
                    projection: Arc::new(unread),
                    transform: MarketTransform::IDENTITY,
                    fading: None,
                }
            }
        };
        self.held = Some(((heat.cloned(), clock, grouping), placed.clone()));
        placed
    }

    /// Carry `heat`, the live lane's book ([`PastHeat::from_live_lane`]),
    /// onto every clock no book was read for yet: the tape held out of live
    /// keeps the bands it showed instead of a blank lane.
    pub fn seed(&mut self, heat: PastHeat) {
        self.last = Some(Arc::new(heat));
        self.joined = None;
        self.held = None;
        self.fading = None;
    }

    /// One frame painted: the book a read replaced fades one step further.
    pub fn advance_frame(&mut self) {
        if let Some(fade) = &mut self.fading {
            fade.frames_left -= 1;
            if fade.frames_left == 0 {
                // The last frame placed still wore the fade.
                self.fading = None;
                self.held = None;
            }
        }
    }

    /// Whether a replaced book still fades out, so the shell paints again.
    #[must_use]
    pub fn fading(&self) -> bool {
        self.fading.is_some()
    }

    /// The replaced book on `clock` as it fades ([`FadingHeat`]).
    fn fading_at(
        &mut self,
        (end_ms, window_ms, slot_count): (i64, i64, usize),
    ) -> Option<Arc<FadingHeat>> {
        let fade = self.fading.as_mut()?;
        let (book, frame) = (&fade.book, (window_ms, slot_count));
        let reference = book.reference(window_ms);
        let projection = match &fade.placed {
            Some((at, placed)) if *at == frame => Arc::clone(placed),
            _ => {
                let mut fading: Vec<_> = book.edge_carry().collect();
                if let Some((from, until)) = fade.added {
                    // One carried row a side, as tall as any pane, stands for
                    // its stretch.
                    let before = fading.iter().find(|cell| cell.x1 <= 0.0);
                    let after = fading.iter().find(|cell| cell.x0 >= 1.0);
                    fading = [(before, (from, 0.0)), (after, (1.0, until))]
                        .into_iter()
                        .filter(|(_, (x0, x1))| x1 > x0)
                        .filter_map(|(cell, span)| {
                            Some(HeatmapCell {
                                x0: span.0,
                                x1: span.1,
                                y0: -EDGE_CARRY_SPANS,
                                y1: EDGE_CARRY_SPANS,
                                ..cell?.clone()
                            })
                        })
                        .collect();
                } else {
                    fading.extend(book.cells.iter().cloned());
                }
                let mut placed = book.blank();
                placed.lane_ms = Some(reference);
                placed.price_window = Some(book.prices);
                placed.cells = Arc::new(book.on_reference(fading.iter(), window_ms, slot_count));
                let placed = Arc::new(placed);
                fade.placed = Some((frame, Arc::clone(&placed)));
                placed
            }
        };
        let heat = HeldHeat {
            projection,
            transform: MarketTransform::held(
                reference,
                (end_ms, window_ms),
                slot_count,
                book.painted_span(window_ms),
            ),
            fading: None,
        };
        Some(Arc::new(FadingHeat {
            heat,
            weight: fade.frames_left as f32 / (HELD_CROSSFADE_FRAMES + 1) as f32,
            regrouped: fade.added.is_none(),
        }))
    }

    /// Bands read and placed since the pane opened ([`Self::place`]).
    #[must_use]
    pub fn placed_cells(&self) -> u64 {
        self.placed_cells
    }

    fn held_at(
        &mut self,
        heat: &Arc<PastHeat>,
        (end_ms, window_ms, slot_count): (i64, i64, usize),
    ) -> HeldHeat {
        let frame = (window_ms, slot_count);
        let cells = match &self.cells {
            Some((of, at, cells)) if Arc::ptr_eq(of, heat) && *at == frame => Arc::clone(cells),
            _ => {
                let cells = Arc::new(heat.reference_cells(window_ms, slot_count));
                self.placed_cells += heat.cells.len() as u64;
                self.cells = Some((Arc::clone(heat), frame, Arc::clone(&cells)));
                cells
            }
        };
        let reference = heat.reference(window_ms);
        let mut projection = heat.blank();
        projection.lane_ms = Some(reference);
        projection.price_window = Some(heat.prices);
        let painted = heat.painted_span(window_ms);
        let place = Placement::new(
            (heat.from_ms, heat.until_ms),
            (end_ms, window_ms),
            (heat.lead_ms, Some(reference.0)),
            slot_count,
        )
        .map(|place| Placement {
            lead: -painted.0,
            ..place
        });
        if let Some(place) = &place {
            projection.cells = cells;
            heat.lines_and_gaps(&mut projection, place, (end_ms, window_ms));
        }
        HeldHeat {
            projection: Arc::new(projection),
            transform: MarketTransform::held(reference, (end_ms, window_ms), slot_count, painted),
            fading: None,
        }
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
    /// Where the window starts on the clock placed on, in windows: zero on
    /// the window's own clock; on a reference clock
    /// ([`PastHeat::reference`]) every piece also carries its span there.
    offset: Option<f64>,
}

/// One placed piece: frame `x0`, `x1`, and its span on the dots' clock when
/// it lies in an inset or the clock is a reference ([`HeatmapCell::lead_span`]).
type Piece = (f64, f64, Option<(f64, f64)>);

impl Placement {
    fn new(
        (from_ms, until_ms): (i64, i64),
        (end_ms, window_ms): (i64, i64),
        (lead_ms, reference_ms): (i64, Option<i64>),
        slot_count: usize,
    ) -> Option<Self> {
        let (span_ms, window_ms) = (until_ms - from_ms, window_ms.max(1));
        (slot_count >= 1 && span_ms >= 0).then(|| {
            let regions = slot_count as f64;
            let window_start_ms = end_ms.saturating_sub(window_ms);
            Self {
                from_ms: from_ms as f64,
                span_ms: span_ms as f64,
                window_start_ms: window_start_ms as f64,
                window_ms: window_ms as f64,
                lead: lead_ms.max(0) as f64 / window_ms as f64,
                lane_x0: (regions - 1.0) / regions,
                lane_width: 1.0 / regions,
                offset: reference_ms
                    .map(|reference| (window_start_ms - reference) as f64 / window_ms as f64),
            }
        })
    }

    /// Where `time_ms` sits on the window, unclamped: 0 at its start, 1 at its end.
    fn time_unit(&self, time_ms: f64) -> f64 {
        (time_ms - self.window_start_ms) / self.window_ms
    }

    /// The window's unit `unit` as `x` on the clock placed on.
    fn x(&self, unit: f64) -> f64 {
        self.lane_x0 + (unit + self.offset.unwrap_or(0.0)) * self.lane_width
    }

    /// The window's units `[from, to]` as a span on the clock placed on.
    fn span(&self, from: f64, to: f64) -> (f64, f64) {
        let offset = self.offset.unwrap_or(0.0);
        (from + offset, to + offset)
    }

    /// Where `time_ms` lands on the lane, clamped to the window.
    fn at(&self, time_ms: f64) -> f64 {
        self.x(self.time_unit(time_ms).clamp(0.0, 1.0))
    }

    /// [`Self::time_unit`] of a fraction of the blocks: of the whole
    /// millisecond it stands for, so a band lands where the live lane put it.
    fn unit(&self, x: f64) -> f64 {
        self.time_unit((self.from_ms + x * self.span_ms).round())
    }

    /// The window units `[u0, u1]` cut into lead, window and trail, each only
    /// where it is not empty.
    fn pieces(&self, u0: f64, u1: f64) -> impl Iterator<Item = Piece> + '_ {
        [
            (-self.lead, 0.0, Some(0.0)),
            (0.0, 1.0, None),
            (1.0, 1.0 + self.lead, Some(1.0)),
        ]
        .into_iter()
        .filter_map(move |(low, high, inset)| {
            let (from, to) = (u0.max(low), u1.min(high));
            (to > from).then(|| match inset {
                Some(edge) => (self.x(edge), self.x(edge), Some(self.span(from, to))),
                None => (
                    self.x(from),
                    self.x(to),
                    self.offset.map(|_| self.span(from, to)),
                ),
            })
        })
    }
}

/// The book of `blocks` and `lead`'s milliseconds a side
/// ([`PastHeat::lead_ms`]) for a tape showing `window_ms`, read from the
/// history alone, as the held tape's is out of the chunks it shares with the
/// live lane (`past_book.rs`).
#[cfg(test)]
#[must_use]
pub(crate) fn project_past_heat(
    history: &LiquidityHistory,
    blocks: (i64, i64),
    lead: (i64, bool),
    window_ms: i64,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> PastHeat {
    let tiles = &mut Default::default();
    let on = (prices, grouping);
    crate::projection::past_book::read_book(history, tiles, blocks, lead, window_ms, on)
}

/// A stretch of the tape, `[x0, x1]`, with no book read for `reason`.
pub(in crate::projection) fn reason_gap(x0: f64, x1: f64, reason: &str) -> GapPrimitive {
    GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1,
        reason: reason.to_owned(),
        lead_span: None,
    }
}
