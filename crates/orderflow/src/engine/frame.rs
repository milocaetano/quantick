//! The projection request a chart frame sends, its cache layout key and the visible frame it gets back.
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use quantick_engine::Bar;

use super::price_rows::PriceRows;
use crate::projection::GapPrimitive;
use crate::rebuild_cause::{LayoutPart, RequestPart};
use crate::{DotScale, DotZoom, HeatmapCell, HeatmapProjection, LiveEdge, reserved_span_ms};

/// How close to the newest instant, in normalized x, a cell must end to be
/// part of the newest book.
const NEWEST_EPSILON: f64 = 1e-6;

/// One visible, already-projected order-flow frame.
#[derive(Clone)]
pub struct VisibleOrderflow {
    pub projection: Arc<HeatmapProjection>,
    pub first_bar_index: usize,
    pub slot_count: usize,
    /// Each bar's open, in slot order: what names it once the slots moved.
    pub opens: Arc<[i64]>,
    /// The market-time edge used to project this frame.
    pub live_edge: Option<LiveEdge>,
    /// Whether the frame was built over the newest bar of the series, so its
    /// newest book is the book at its live edge.
    pub on_newest_bar: bool,
    /// The rungs and size scales this frame's volume dots were built on;
    /// `None` when the frame holds no dots.
    pub volume_dots: Option<DotScale>,
    /// The first instant whose book is still kept, none before any is: no
    /// bar that ended by it has a book to read.
    pub book_from_ms: Option<i64>,
    /// Where the recorded book began, kept or evicted since; it never moves.
    pub recorded_from_ms: Option<i64>,
    /// Accepted prints `projection` does not hold yet, beside it.
    pub tape_overlay: Option<Arc<crate::projection::TapeOverlay>>,
}

#[cfg(any(test, feature = "test-support"))]
impl VisibleOrderflow {
    /// A test frame of `slot_count` slots from bar 0 over `projection`: no
    /// lane, on the newest bar. Tests vary it with `..`.
    #[must_use]
    pub fn fixture(projection: Arc<HeatmapProjection>, slot_count: usize) -> Self {
        Self {
            projection,
            first_bar_index: 0,
            slot_count,
            opens: Arc::default(),
            live_edge: None,
            on_newest_bar: true,
            volume_dots: None,
            book_from_ms: None,
            recorded_from_ms: None,
            tape_overlay: None,
        }
    }
}

impl VisibleOrderflow {
    /// How many of its regions are bars; the lane is the one that is not.
    #[must_use]
    pub fn bar_slots(&self) -> usize {
        (self.slot_count).saturating_sub(usize::from(self.live_edge.is_some()))
    }

    /// The gap still open at the frame's newest instant: no book stands there.
    #[must_use]
    pub fn gap_at_newest(&self) -> Option<&GapPrimitive> {
        let edge = self.projection.live_now_x.unwrap_or(1.0) - NEWEST_EPSILON;
        let mut gaps = self.projection.gaps.iter();
        gaps.find(|gap| gap.lead_span.is_none() && gap.x1 >= edge)
    }

    /// The frame's newest book image: its exact current rows when it read
    /// them, otherwise every row standing at the newest instant any cell
    /// reaches.
    pub fn newest_book_cells(&self) -> impl Iterator<Item = Cow<'_, HeatmapCell>> {
        let cells = &self.projection;
        let current = cells.cells.iter().any(|cell| cell.current_book);
        // The current rows are in no bar's tile.
        let bands = || cells.heat_cells_of(move |_| !current);
        let latest = bands()
            .filter(|cell| cell.lead_span.is_none())
            .map(|cell| cell.x1)
            .fold(f64::NEG_INFINITY, f64::max);
        bands().filter(move |cell| {
            if current {
                cell.current_book
            } else {
                cell.lead_span.is_none() && cell.x1 >= latest - NEWEST_EPSILON
            }
        })
    }

    /// This frame on the tape's clock `edge`, where its dots are placed, so
    /// the painter moves the lane's book there too
    /// ([`MarketTransform`](crate::projection::MarketTransform)); itself when the frame
    /// has no lane, `edge` is `None` or nothing moved.
    #[must_use]
    pub fn on_clock(self: Arc<Self>, edge: Option<LiveEdge>) -> Arc<Self> {
        match edge {
            Some(edge) if self.live_edge.is_some_and(|own| own != edge) => Arc::new(Self {
                live_edge: Some(edge),
                ..(*self).clone()
            }),
            _ => self,
        }
    }

    /// The oldest global bar slot any heatmap cell covers this frame — the
    /// left boundary of the liquidity map on the chart, `None` when the map painted
    /// nothing. O(visible cells), and the caller only asks while a range-profile
    /// drawing exists — never per trade, never unconditionally per frame.
    #[must_use]
    pub fn first_heat_slot(&self) -> Option<usize> {
        if self.slot_count == 0 {
            return None;
        }
        let min_x0 = self
            .projection
            .heat_cells()
            .map(|cell| cell.x0)
            .fold(f64::INFINITY, f64::min);
        if !min_x0.is_finite() {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let region = (min_x0.clamp(0.0, 1.0) * self.slot_count as f64).floor() as usize;
        Some(self.first_bar_index + region.min(self.slot_count - 1))
    }
}

/// Visual identity of one projection request; cache revisions separately prove
/// that equal layouts still describe the same market history and bar timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionLayout {
    first_bar_index: usize,
    slot_count: usize,
    zoom_slots: usize,
    lane: bool,
    on_newest_bar: bool,
    /// The held rows' bits ([`PriceRows::bits`]): a pan or zoom inside them
    /// keys the same layout.
    rows: [u64; 3],
}

impl ProjectionLayout {
    /// The first part, in declaration order, `other` differs in.
    pub(super) fn changed_part(&self, other: &Self) -> Option<LayoutPart> {
        let Self {
            first_bar_index,
            slot_count,
            zoom_slots,
            lane,
            on_newest_bar,
            rows,
        } = *self;
        [
            (
                first_bar_index != other.first_bar_index,
                LayoutPart::FirstBar,
            ),
            (slot_count != other.slot_count, LayoutPart::SlotCount),
            (zoom_slots != other.zoom_slots, LayoutPart::ZoomSlots),
            (lane != other.lane, LayoutPart::Lane),
            (on_newest_bar != other.on_newest_bar, LayoutPart::NewestBar),
            (rows != other.rows, LayoutPart::PriceRows),
        ]
        .into_iter()
        .find_map(|(differs, part)| differs.then_some(part))
    }
}

/// Everything the projection needs from one chart frame, owned so it can cross
/// the worker channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionRequest {
    /// O(1) identity of the chart's current temporal bar partition.
    pub timeline_revision: u64,
    pub first_bar_index: usize,
    /// The most slots a window of the view's zoom spans: the cell cap is
    /// shared over them, so a pan, which keeps them, rebuilds no sealed
    /// bar's tile ([`crate::BarTimeline::with_cap_slots`]). Zero shares it
    /// over this request's own slots.
    pub zoom_slots: usize,
    pub closed: Vec<Bar>,
    pub partial: Option<Bar>,
    /// Whether the chart is drawing its live lane this frame.
    pub lane: bool,
    /// Whether the newest bar of the series is inside this slice; only its slot may be
    /// stretched to the live edge.
    pub on_newest_bar: bool,
    /// The automatic lane window, measured over the newest closed bars of the
    /// whole series rather than the visible slice.
    pub lane_reference_ms: Option<i64>,
    /// Current market time supplied by the caller for an independent tape.
    /// Ordinary lanes retain their event-anchored clock when this is `None`.
    pub lane_now_ms: Option<i64>,
    /// The latest instant the lane may end at while nothing is coming to the tape
    /// ([`crate::tape_clock::TapeHold`]): a book still moving does not walk the
    /// prints out of it. `None` is every live tape.
    pub lane_end_cap_ms: Option<i64>,
    pub price_range: (f64, f64),
    /// The rungs the view chose for volume dots ([`HeatmapConfig::volume_dots`]);
    /// `None` from a caller with no canvas, which then gets plain marks.
    /// Not part of [`Self::layout`]: the settled half keys on the candles' level only,
    /// so a new tape window or tape level never rebuilds it.
    pub dot_zoom: Option<DotZoom>,
}

/// What one paint asks for, each shown side's request in its own slot. A
/// side the pane does not show asks for nothing, so nothing is built for it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideRequests {
    pub trail: Option<ProjectionRequest>,
    pub tape: Option<ProjectionRequest>,
}

impl From<ProjectionRequest> for SideRequests {
    /// A request for the tape alone.
    fn from(request: ProjectionRequest) -> Self {
        Self {
            trail: None,
            tape: Some(request),
        }
    }
}

impl SideRequests {
    /// The request the engine's own frame answers: the tape's, or the
    /// trail's when it shows alone.
    #[must_use]
    pub fn leading(&self) -> Option<&ProjectionRequest> {
        self.tape.as_ref().or(self.trail.as_ref())
    }

    /// The `(low, high)` prices the shown sides cover together.
    #[must_use]
    pub(super) fn price_range(&self) -> Option<(f64, f64)> {
        let asked = self.trail.iter().chain(&self.tape);
        asked
            .map(|request| request.price_range)
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
}

impl ProjectionRequest {
    /// Each requested bar's open, in slot order.
    pub(super) fn opens(&self) -> Arc<[i64]> {
        let bars = self.closed.iter().chain(&self.partial);
        bars.map(|bar| bar.open_time).collect()
    }

    /// This request over its bars `ready`, positions among them. The last
    /// keeps its end, the next one's open.
    #[must_use]
    pub(super) fn over(&self, ready: Range<usize>) -> Self {
        let bars = self.closed.len();
        let mut closed = self.closed[ready.start.min(bars)..ready.end.min(bars)].to_vec();
        let next = self.closed.get(ready.end).or(self.partial.as_ref());
        if let (Some(last), Some(next)) = (closed.last_mut(), next.filter(|_| ready.end <= bars)) {
            last.close_time = next.open_time;
        }
        Self {
            first_bar_index: self.first_bar_index + ready.start,
            closed,
            partial: self.partial.clone().filter(|_| ready.end > bars),
            on_newest_bar: self.on_newest_bar && ready.end >= self.slots(),
            ..self.clone()
        }
    }

    /// How many bars it asks for.
    fn slots(&self) -> usize {
        self.closed.len() + usize::from(self.partial.is_some())
    }

    /// This request's layout over `rows`, the price rows it is built on.
    #[must_use]
    pub(super) fn layout(&self, rows: &PriceRows) -> ProjectionLayout {
        ProjectionLayout {
            first_bar_index: self.first_bar_index,
            slot_count: self.slots(),
            zoom_slots: self.zoom_slots,
            lane: self.lane,
            on_newest_bar: self.on_newest_bar,
            rows: rows.bits(),
        }
    }
}

/// The series' typical bar duration a request carries, or failing that the
/// one its own closed bars suggest: what the lane's window is sized from.
pub(super) fn typical_bar_ms(request: &ProjectionRequest) -> i64 {
    request
        .lane_reference_ms
        .unwrap_or_else(|| reserved_span_ms(&request.closed))
}

impl RequestPart {
    /// The first field, in declaration order, `new` differs from `old` in.
    #[must_use]
    pub fn changed(old: &ProjectionRequest, new: &ProjectionRequest) -> Option<Self> {
        let ProjectionRequest {
            timeline_revision,
            first_bar_index,
            zoom_slots,
            closed,
            partial,
            lane,
            on_newest_bar,
            lane_reference_ms,
            lane_now_ms,
            lane_end_cap_ms,
            price_range,
            dot_zoom,
        } = old;
        [
            (
                *timeline_revision != new.timeline_revision,
                Self::TimelineRevision,
            ),
            (*first_bar_index != new.first_bar_index, Self::FirstBar),
            (*zoom_slots != new.zoom_slots, Self::ZoomSlots),
            (*closed != new.closed, Self::ClosedBars),
            (*partial != new.partial, Self::PartialBar),
            (*lane != new.lane, Self::Lane),
            (*on_newest_bar != new.on_newest_bar, Self::OnNewestBar),
            (
                *lane_reference_ms != new.lane_reference_ms,
                Self::LaneReference,
            ),
            (*lane_now_ms != new.lane_now_ms, Self::LaneNow),
            (*lane_end_cap_ms != new.lane_end_cap_ms, Self::LaneEndCap),
            (*price_range != new.price_range, Self::PriceRange),
            (*dot_zoom != new.dot_zoom, Self::DotZoom),
        ]
        .into_iter()
        .find_map(|(differs, part)| differs.then_some(part))
    }
}

#[cfg(test)]
#[path = "frame_tests.rs"]
mod frame_tests;
