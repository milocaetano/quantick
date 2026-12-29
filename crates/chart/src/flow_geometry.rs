//! The order-flow pane's geometry: where a normalized projection coordinate
//! lands on screen, and which pane — the candles' history or the live tape —
//! it lands in.
//!
//! Every order-flow layer asks this one mapping, so they cannot grow two pixel
//! mappings. It speaks [`FlowRect`], which the window converts; nothing here paints.

use std::ops::Range;

use quantick_engine::Bar;
use quantick_orderflow::engine::VisibleOrderflow;
pub use quantick_orderflow::projection::EventBand;
use quantick_orderflow::projection::TapeHorizontalGeometry as TapeGeometry;
use quantick_orderflow::projection::finite_unit_f64;
use quantick_orderflow::projection::{HeldHeat, MarketTransform};
use quantick_orderflow::{HeatmapCell, PaneGeometry, lane_bars};

use crate::pane_split::PaneSides;
use crate::viewport::Viewport;

/// A horizontal pixel span, where there is one.
pub type Span = Option<(f32, f32)>;

/// An axis-aligned box, in the window's points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlowRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl FlowRect {
    /// The box nothing is inside: intersecting with it yields nothing too.
    pub const NOTHING: Self = Self {
        left: f32::INFINITY,
        top: f32::INFINITY,
        right: f32::NEG_INFINITY,
        bottom: f32::NEG_INFINITY,
    };

    /// The box spanning two corners in any order.
    #[must_use]
    pub fn from_corners((x0, y0): (f32, f32), (x1, y1): (f32, f32)) -> Self {
        Self {
            left: x0.min(x1),
            top: y0.min(y1),
            right: x0.max(x1),
            bottom: y0.max(y1),
        }
    }

    #[must_use]
    pub fn width(self) -> f32 {
        self.right - self.left
    }

    #[must_use]
    pub fn height(self) -> f32 {
        self.bottom - self.top
    }

    #[must_use]
    pub fn is_finite(self) -> bool {
        [self.left, self.top, self.right, self.bottom]
            .iter()
            .all(|edge| edge.is_finite())
    }

    /// Whether the box has room on both axes.
    #[must_use]
    pub fn is_positive(self) -> bool {
        self.width() > 0.0 && self.height() > 0.0
    }

    /// The part of this box inside `other`; it may come out inverted, which
    /// covers nothing.
    #[must_use]
    pub fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    #[must_use]
    pub fn with_right(self, right: f32) -> Self {
        Self { right, ..self }
    }
}

/// Screen x where the history pane ends and the live lane begins.
///
/// A property of the chart rect alone, so panning and zooming leave the tape.
/// `None` with no lane or a lane wider than the chart; a lane as wide as the
/// chart is a tape-only pane, its divider on the chart's left edge.
#[must_use]
pub fn lane_divider_x(chart_rect: FlowRect, lane_width_px: f32) -> Option<f32> {
    (lane_width_px.is_finite() && lane_width_px > 0.0 && lane_width_px <= chart_rect.width())
        .then_some(chart_rect.right - lane_width_px)
}

/// What one frame's flow projection window is decided from: the candles'
/// visible slice, the venue prefix before the engine's own bars, and the
/// panes the flow layers paint into.
#[derive(Debug, Clone, Copy)]
pub struct FlowWindowInputs<'a> {
    pub viewport: &'a Viewport,
    /// Total slots: prefix, closed bars and the forming one.
    pub total: usize,
    /// Venue bars before the first state bar; they carry no tape.
    pub prefix_len: usize,
    /// The visible `start..end` slots, global (prefix included).
    pub start: usize,
    pub end: usize,
    /// Prefix and closed bars: the forming bar's global slot.
    pub closed_total: usize,
    /// The whole flow canvas, lane included.
    pub chart: FlowRect,
    /// The candles' own pane: the one right edge candles and flow layers share.
    pub history: FlowRect,
    /// Width of the live lane; `0.0` when the frame draws none.
    pub lane_width_px: f32,
}

/// The window the book worker projects for one frame.
///
/// The projection builds a lane exactly when the layout draws one. Tied to
/// the lane's width rather than restated, because the two decide the same
/// thing: with them apart, the newest prints would be clustered and sized as
/// lane prints and then squeezed into a single candle slot.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowWindow {
    /// The visible slots relative to the first state bar, saturating inside
    /// the venue prefix.
    pub slots: Range<usize>,
    /// The global `start..end` slots the book worker projects: the visible
    /// slice widened by [`overscan`], so a small wheel zoom or pan lands on
    /// slots the published frame already holds.
    pub projected: (usize, usize),
    /// Where the projection's timeline starts. Only the engine's own bars
    /// carry tape, so it is the first *state* bar's global slot of
    /// [`Self::projected`]: when it straddles the venue seam (a time-cutting
    /// flow pane, audit S1), that is the seam itself, not its first slot.
    pub first_state_slot: usize,
    /// The projected slots' size on screen: their width and the canvas height.
    pub pixels: (f32, f32),
    /// The state-relative bar span the candles' pane shows, `(left, right)`.
    pub clip: (f64, f64),
    /// The gap between the candles' right edge and the lane divider.
    pub trail_strip_px: f32,
    /// Whether the projection builds a lane.
    pub lane: bool,
    /// Whether the projected slice reaches the newest bar.
    pub on_newest_bar: bool,
    /// The most slots [`Self::projected`] spans at this zoom, wherever the
    /// view stands ([`overscan_reach`]): a pan keeps it.
    pub zoom_slots: usize,
    px_per_bar: f32,
    lane_width_px: f32,
}

impl FlowWindow {
    #[must_use]
    pub fn new(inputs: FlowWindowInputs<'_>) -> Self {
        let FlowWindowInputs {
            viewport,
            total,
            prefix_len,
            start,
            end,
            closed_total,
            chart,
            history,
            lane_width_px,
        } = inputs;
        let px_per_bar = viewport.px_per_bar();
        let slots = start.saturating_sub(prefix_len)..end.saturating_sub(prefix_len);
        let right = viewport.right_edge_bar(total) as f64 + 1.0 - prefix_len as f64;
        let left = right - history.width() as f64 / px_per_bar as f64;
        let projected = overscan(start, end, total);
        Self {
            pixels: (slots.len() as f32 * px_per_bar, chart.height()),
            slots,
            projected,
            first_state_slot: projected.0.min(closed_total).max(prefix_len),
            clip: (left, right),
            trail_strip_px: chart.right - lane_width_px - history.right,
            lane: lane_width_px > 0.0,
            on_newest_bar: projected.1 == total,
            zoom_slots: overscan_reach(history.width(), px_per_bar),
            px_per_bar,
            lane_width_px,
        }
    }

    /// The pane facts the dots are sized and placed from, with the series'
    /// bars the tape may reach ([`lane_bars`]) over `window_ms` of market time.
    #[must_use]
    pub fn pane_geometry(
        &self,
        closed: &[Bar],
        partial: Option<&Bar>,
        window_ms: i64,
    ) -> PaneGeometry {
        PaneGeometry {
            px_per_bar: self.px_per_bar,
            lane_width_px: self.lane_width_px,
            lane_window_ms: window_ms,
            height_px: self.pixels.1,
            lane_bars: lane_bars(closed, partial, window_ms),
        }
    }
}

/// The least of a slot's width, in px, that counts as showing in a rect
/// ([`ProjectedLayout::slots_within`]).
const SLOT_HAIR_PX: f32 = 0.25;

/// The fewest slots [`overscan`] widens a side by.
const OVERSCAN_MIN_BLOCK: usize = 4;

/// The global slots to project for the visible `start..end` of `total`.
///
/// A published frame covers only the slots it was built over, and a settled
/// rebuild takes the worker hundreds of milliseconds on a deep book, so a
/// frame built over exactly the visible slice left every zoom-out or pan a
/// pending band until the next one arrived. Each side is widened by at least
/// one block of a quarter of the slice, and both ends snap to that block, so
/// the request stays identical — no rebuild — while the view moves inside it,
/// and a slice up to a block wider still lands on the frame on screen. The
/// block is a power of two, so a zoom changes it only at doublings. The right
/// end is never widened past the newest slot.
#[must_use]
pub fn overscan(start: usize, end: usize, total: usize) -> (usize, usize) {
    let end = end.min(total);
    let start = start.min(end);
    let block = overscan_block(end - start);
    let low = (start / block).saturating_sub(1) * block;
    let high = end
        .div_ceil(block)
        .saturating_add(1)
        .saturating_mul(block)
        .min(total);
    (low, high)
}

/// The block [`overscan`] widens each side of a `slots`-wide slice by.
fn overscan_block(slots: usize) -> usize {
    (slots / 4).max(OVERSCAN_MIN_BLOCK).next_power_of_two()
}

/// The most slots [`overscan`] projects for a pane `width` px wide at
/// `px_per_bar`: the widest slice it shows, and up to two blocks each side
/// but for one slot, as its ends snap outward to the block.
#[must_use]
pub fn overscan_reach(width: f32, px_per_bar: f32) -> usize {
    let shown = (width / px_per_bar).ceil();
    let shown = if shown.is_finite() && shown > 0.0 {
        shown as usize + 1
    } else {
        1
    };
    shown + 4 * overscan_block(shown)
}

/// Mapping between normalized projection coordinates and the chart viewport.
#[derive(Debug, Clone, Copy)]
pub struct ProjectedLayout<'a> {
    pub chart_rect: FlowRect,
    pub viewport: &'a Viewport,
    pub total_bars: usize,
    pub first_bar_index: usize,
    /// Regions the normalized x axis is divided into: one per bar, plus the
    /// live lane when the frame has one.
    pub slot_count: usize,
    /// Venue bars before the first state bar: no book was recorded under them.
    pub prefix_len: usize,
    /// Width in pixels of the live lane's pane, taken off the right edge of
    /// the chart; `0.0` means the frame has no lane.
    pub lane_width_px: f32,
    /// The live strip left of the divider: the candles' pane ends before it.
    pub trail_strip_px: f32,
    /// The trail's price gutter left of the divider ([`Self::with_sides`]).
    pub inner_gutter_px: f32,
    /// Where the tape's chart ends; the chart's own foot without a split.
    pub tape_bottom: f32,
    /// Whether the chart is upside down; the flip happens here, where the candles'
    /// own scale flips, so the map, the bubbles and the bars turn over together.
    pub inverted: bool,
    /// Every position is on the tape, its opening too: a held tape's book.
    pub lane_only: bool,
    /// Native tape time inset the lane's depth, reductions and picking share
    /// with the dots; `None` keeps them linear (see `from_style`).
    pub tape_geometry: Option<TapeGeometry>,
    /// The frame's book moved onto the tape's clock its dots are placed on
    /// and the price axis painted now; the identity paints it where it was
    /// projected.
    pub transform: MarketTransform,
}

impl<'a> ProjectedLayout<'a> {
    #[must_use]
    pub fn new(
        chart_rect: FlowRect,
        viewport: &'a Viewport,
        total_bars: usize,
        first_bar_index: usize,
        slot_count: usize,
        lane_width_px: f32,
    ) -> Self {
        Self {
            chart_rect,
            viewport,
            total_bars,
            first_bar_index,
            slot_count,
            prefix_len: 0,
            lane_width_px: if lane_width_px.is_finite() {
                lane_width_px.max(0.0)
            } else {
                0.0
            },
            trail_strip_px: 0.0,
            inner_gutter_px: 0.0,
            tape_bottom: chart_rect.bottom,
            inverted: false,
            lane_only: false,
            tape_geometry: None,
            transform: MarketTransform::IDENTITY,
        }
    }

    /// The same layout with each side's own rectangle, as `sides` says.
    #[must_use]
    pub fn with_sides(mut self, sides: PaneSides) -> Self {
        let chart = self.chart_rect;
        self.inner_gutter_px = sides.inner_gutter(chart).map_or(0.0, FlowRect::width);
        if sides.seam(chart).is_some() {
            self.tape_bottom = sides.plot(chart).bottom;
        }
        self
    }

    /// Whether the two sides stand on rectangles of their own.
    #[must_use]
    pub fn sides_apart(self) -> bool {
        self.inner_gutter_px > 0.0 || self.tape_bottom != self.chart_rect.bottom
    }

    /// The layout the tape is painted on: as tall as its own chart.
    #[must_use]
    pub fn on_tape_side(mut self) -> Self {
        self.chart_rect.bottom = self.tape_bottom;
        self
    }

    /// The candles' half: the chart left of the trail's gutter, or of the
    /// divider without one, the live strip included.
    #[must_use]
    pub fn trail_half(self) -> FlowRect {
        let divider = self.lane_rect().left;
        self.chart_rect.with_right(divider - self.inner_gutter_px)
    }

    /// The same layout painting the frame's book through `transform`.
    #[must_use]
    pub fn with_transform(mut self, transform: MarketTransform) -> Self {
        self.transform = transform;
        self
    }

    /// The same layout painting `frame`'s book where the bubbles are placed
    /// this frame: on the tape's clock and on `axis`, the `(low, high)` price
    /// axis painted now ([`MarketTransform::between`]). The depth pass and
    /// the pointer both go through here, so they read the same rows.
    #[must_use]
    pub fn on_frame(self, frame: &VisibleOrderflow, axis: Option<(f64, f64)>) -> Self {
        self.with_transform(
            MarketTransform::between(&frame.projection, frame.live_edge, frame.slot_count, axis)
                .carrying_to_now(&frame.projection),
        )
    }

    /// The same layout painting `held`, the book beside a tape held in the
    /// past, on the tape alone: moved onto the held clock by its own shift
    /// and onto `axis`, the `(low, high)` price axis painted now, from the
    /// rows it was read on.
    #[must_use]
    pub fn on_held(self, held: &HeldHeat, axis: Option<(f64, f64)>) -> Self {
        let transform = match axis {
            Some(axis) => held.transform.onto_axis(&held.projection, axis),
            None => held.transform,
        };
        self.with_lane_only().with_transform(transform)
    }

    /// The candles' pane alone, its regions the `count` bars from global slot
    /// `first`, each on the slot it has now, painted where it was placed.
    #[must_use]
    pub fn bars_only(self, first: usize, count: usize) -> Self {
        Self {
            chart_rect: self.history_rect(),
            first_bar_index: first,
            slot_count: count,
            lane_width_px: 0.0,
            trail_strip_px: 0.0,
            lane_only: false,
            tape_geometry: None,
            transform: MarketTransform::IDENTITY,
            ..self
        }
    }

    /// The same layout upside down when `inverted` — see the field's note.
    #[must_use]
    pub fn with_inverted(mut self, inverted: bool) -> Self {
        self.inverted = inverted;
        self
    }

    /// For primitives on the tape alone: its opening maps to the divider.
    #[must_use]
    pub fn with_lane_only(mut self) -> Self {
        self.lane_only = true;
        self
    }

    #[must_use]
    pub fn x(self, normalized: f64) -> f32 {
        let normalized = finite_unit_f64(normalized) as f32;
        let regions = self.slot_count as f32;
        // `region_pos` is the position in region units over `[0, regions]`.
        // Bars go through the viewport, left of the divider; the lane (the last
        // region) is a fixed band of screen, mapped linearly.
        let region_pos = normalized * regions;
        let boundary = regions - 1.0;
        match self.lane_left_x() {
            Some(divider) if regions >= 1.0 && (self.lane_only || region_pos > boundary) => {
                divider
                    + self.tape_geometry.map_or_else(
                        || (region_pos - boundary).max(0.0) * self.lane_width_px,
                        |geometry| geometry.x(f64::from((region_pos - boundary).max(0.0))),
                    )
            }
            _ => self.x_at_ext(region_pos),
        }
    }

    /// Screen x of a position measured in candle widths from the first slot.
    #[must_use]
    fn x_at_ext(self, ext_pos: f32) -> f32 {
        let position = self.first_bar_index as f32 - 0.5 + ext_pos;
        self.viewport
            .x_at_bar_position(position, self.history_right(), self.total_bars)
    }

    /// Screen x of the left edge of global bar slot `slot`, on the frame's
    /// own mapping: a slot past the newest bar lands in the forward space.
    #[must_use]
    pub fn slot_edge_x(self, slot: usize) -> f32 {
        self.x_at_ext(slot as f32 - self.first_bar_index as f32)
    }

    /// The global slots of `slots` that show in `rect` more than a hair
    /// ([`SLOT_HAIR_PX`]) of their width: a rect cut on slot edges names
    /// its own slots, never a neighbour. Measured beside the rect: from far
    /// off it, a long history's f32 edges would misplace every slot.
    #[must_use]
    pub fn slots_within(self, slots: Range<usize>, rect: FlowRect) -> Range<usize> {
        // Measured twice: from the frame's first slot, then again from the
        // slot that found, beside the rect, where f32 edges are exact.
        let near = |base: usize| {
            let x0 = self.slot_edge_x(base);
            let step = self.slot_edge_x(base + 1) - x0;
            (step.is_finite() && step > 0.0)
                .then_some(move |x: f32| (base as f64 + f64::from((x - x0) / step)).max(0.0))
        };
        let Some(at) = near(self.first_bar_index) else {
            return slots.start..slots.start;
        };
        let Some(at) = near(at(rect.left).round() as usize) else {
            return slots.start..slots.start;
        };
        let first = (at(rect.left + SLOT_HAIR_PX).floor() as usize).max(slots.start);
        let end = (at(rect.right - SLOT_HAIR_PX).ceil() as usize).min(slots.end);
        first..end.max(first)
    }

    /// `band`'s width over one heat cell's rows, grown to `min` height like
    /// any band: a carried book row.
    #[must_use]
    pub fn carried_rect(self, band: FlowRect, cell: &HeatmapCell, min: f32) -> FlowRect {
        let corners = ((band.left, self.y(cell.y0)), (band.right, self.y(cell.y1)));
        readable_band(FlowRect::from_corners(corners.0, corners.1), min, band)
    }

    /// The candles' pane over the bars newer than this frame's first
    /// `bar_slots` slots, up to the newest bar, and how many such bars there
    /// are: bars on screen the frame was not built over. `None` when the frame
    /// reaches the newest bar or none of the newer bars is in the pane.
    #[must_use]
    pub fn uncovered_newest(self, bar_slots: usize) -> Option<(FlowRect, usize)> {
        let newest = self.total_bars.saturating_sub(self.first_bar_index);
        let missing = newest
            .checked_sub(bar_slots)
            .filter(|missing| *missing > 0)?;
        let history = self.history_rect();
        let left = self.x_at_ext(bar_slots as f32).max(history.left);
        let right = self.x_at_ext(newest as f32).min(history.right);
        (right > left).then_some((
            FlowRect {
                left,
                right,
                ..history
            },
            missing,
        ))
    }

    /// Screen x where the live lane opens. `None` when this frame has no lane.
    #[must_use]
    pub fn lane_left_x(self) -> Option<f32> {
        lane_divider_x(self.chart_rect, self.lane_width_px)
    }

    /// Right edge of the candles' own pane: the divider when a lane is drawn,
    /// less the strip standing left of it; the chart's right edge otherwise.
    #[must_use]
    fn history_right(self) -> f32 {
        self.lane_left_x().map_or(self.chart_rect.right, |divider| {
            (divider - self.trail_strip_px).max(self.chart_rect.left)
        })
    }

    /// The candles' pane — everything left of the divider.
    #[must_use]
    pub fn history_rect(self) -> FlowRect {
        self.chart_rect.with_right(self.history_right())
    }

    /// The tape's pane — everything right of the divider.
    #[must_use]
    pub fn lane_rect(self) -> FlowRect {
        let left = self.lane_left_x().unwrap_or(self.chart_rect.right);
        FlowRect {
            left,
            ..self.chart_rect
        }
    }

    /// Whether a normalized position belongs to the tape; always `false` with no lane.
    #[must_use]
    pub fn in_lane(self, normalized: f64) -> bool {
        let regions = self.slot_count as f64;
        self.lane_left_x().is_some()
            && self.slot_count >= 1
            && (self.lane_only || finite_unit_f64(normalized) > (regions - 1.0) / regions)
    }

    /// The pane a normalized position belongs to.
    ///
    /// Clipping each primitive to its pane keeps the two from drawing into each
    /// other: a candle scrolls out of sight behind the tape instead of over it.
    #[must_use]
    pub fn pane(self, normalized: f64) -> FlowRect {
        if self.lane_left_x().is_none() {
            return self.chart_rect;
        }
        if self.in_lane(normalized) {
            self.lane_rect()
        } else {
            self.history_rect()
        }
    }

    /// The pane a band spans.
    ///
    /// One that crosses the divider belongs to both panes and is clipped by
    /// neither, unless its history end has scrolled off the candles' pane: then
    /// only the part inside the tape's own window is painted.
    #[must_use]
    pub fn span_pane(self, x0: f64, x1: f64) -> FlowRect {
        let low = self.pane(x0.min(x1));
        let high = self.pane(x0.max(x1));
        if low == high {
            return low;
        }
        if self.x(x0.min(x1)) >= self.history_right() {
            return self.lane_rect();
        }
        self.chart_rect
    }

    /// The region a layer switched on for `chart`, `lane` or both may paint.
    ///
    /// `None` when neither pane draws it. Returning a region rather than filtering
    /// primitives keeps a run crossing the divider one band, cut at the divider
    /// rather than dropped, at one clip rect per frame.
    #[must_use]
    pub fn layer_clip(self, chart: bool, lane: bool) -> Option<FlowRect> {
        match (chart, lane) {
            (true, true) => Some(self.chart_rect),
            // With no lane there is only one pane, and it is the chart's.
            (true, false) => Some(if self.lane_left_x().is_some() {
                self.history_rect()
            } else {
                self.chart_rect
            }),
            (false, true) => self.lane_left_x().is_some().then(|| self.lane_rect()),
            (false, false) => None,
        }
    }

    #[must_use]
    pub fn y(self, normalized: f64) -> f32 {
        self.y_unclamped(finite_unit_f64(normalized))
    }

    /// [`Self::y`] off the chart too: a volume dot off the price window is
    /// hidden by its pane's clip rather than piled on the edge.
    #[must_use]
    pub fn y_unclamped(self, normalized: f64) -> f32 {
        let normalized = self.transform.y(normalized);
        let unit = if normalized.is_finite() {
            normalized as f32
        } else {
            0.0
        };
        let unit = if self.inverted { 1.0 - unit } else { unit };
        self.chart_rect.top + unit * self.chart_rect.height()
    }

    #[must_use]
    pub fn band(self, x0: f64, x1: f64, y0: f64, y1: f64, min_height: f32) -> FlowRect {
        // A lane cell can begin exactly at the shared slot boundary. Its
        // opening belongs to the padded tape, while a historical cell ending
        // there still belongs to the candles' viewport.
        // Divided as cells are placed: `1 - 1/7` lies past `6/7`.
        let regions = self.slot_count.max(1) as f64;
        let lane_start = (regions - 1.0) / regions;
        let time = if self.lane_left_x().is_some() && x0 >= lane_start && x1 > lane_start {
            self.with_lane_only()
        } else {
            self
        };
        let corners = ((time.x(x0), self.y(y0)), (time.x(x1), self.y(y1)));
        readable_band(
            FlowRect::from_corners(corners.0, corners.1),
            min_height,
            self.span_pane(x0, x1),
        )
    }

    /// Screen rectangle one heat cell paints over, for the painter and the
    /// pointer alike; nothing for a current row that only previews the book.
    /// The native tape's book spans its whole lane (`book_span_px`).
    #[must_use]
    pub fn heat_cell_rect(self, cell: &HeatmapCell, min: f32, to_edge: bool) -> FlowRect {
        let inset = self.tape_geometry.is_some();
        let Some(cell) = self.transform.cell_on(cell, inset) else {
            return FlowRect::NOTHING;
        };
        let cell = cell.as_ref();
        let (top, bottom) = (self.y(cell.y0), self.y(cell.y1));
        match self.tape_x(|tape| tape.book_span_px(cell, self.slot_count, to_edge)) {
            // A lead cut away at the pane edge paints and hits nothing.
            Some((x0, x1)) if x1 <= x0 => FlowRect::NOTHING,
            Some((x0, x1)) => readable_band(
                FlowRect::from_corners((x0, top), (x1, bottom)),
                min,
                self.lane_rect(),
            ),
            // Nor does a band wholly in an inset this tape does not have.
            None if cell.x1 <= cell.x0 && (cell.current_book || cell.lead_span.is_some()) => {
                FlowRect::NOTHING
            }
            None => self.band(cell.x0, cell.x1, cell.y0, cell.y1, min),
        }
    }

    /// Screen x of a span the native tape places from its lane's left edge.
    pub fn tape_x(self, span: impl FnOnce(TapeGeometry) -> Span) -> Span {
        let (left, tape) = self.lane_left_x().zip(self.tape_geometry)?;
        span(tape).map(|(x0, x1)| (left + x0, left + x1))
    }

    /// Snapshot preview in the blank forward space, without stretching any
    /// historical interval or borrowing the tape's oldest timestamp.
    #[must_use]
    pub fn current_book_preview_rect(self, y0: f64, y1: f64) -> FlowRect {
        let (top, bottom) = (self.y(y0).min(self.y(y1)), self.y(y0).max(self.y(y1)));
        FlowRect {
            left: self.x_at_ext(self.slot_count.saturating_sub(1) as f32),
            top,
            right: self.history_right(),
            bottom,
        }
        .intersect(self.history_rect())
    }

    #[must_use]
    pub fn event_band(self, x: f64, y0: f64, y1: f64, min_height: f32) -> EventBand {
        let row = self.band(x, x, y0, y1, min_height);
        EventBand {
            x: if self.tape_geometry.is_some() && x >= 1.0 - 1.0 / self.slot_count.max(1) as f64 {
                self.with_lane_only().x(x)
            } else {
                self.x(x)
            },
            top: row.top,
            bottom: row.bottom,
        }
    }
}

/// `rect` grown about its centre to `minimum_height` (never under half a
/// point either way), then clipped to `clip`; nothing when it is not finite.
fn readable_band(rect: FlowRect, minimum_height: f32, clip: FlowRect) -> FlowRect {
    if !rect.is_finite() {
        return FlowRect::NOTHING;
    }
    let minimum_height = minimum_height.max(0.5);
    let readable = if rect.height() < minimum_height {
        let (half_width, half_height) = (rect.width().max(0.5) * 0.5, minimum_height * 0.5);
        let (cx, cy) = (
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        );
        FlowRect {
            left: cx - half_width,
            top: cy - half_height,
            right: cx + half_width,
            bottom: cy + half_height,
        }
    } else {
        rect
    };
    readable.intersect(clip)
}

#[cfg(test)]
#[path = "flow_geometry_tests.rs"]
mod tests;
