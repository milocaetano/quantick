//! The projection request a chart frame sends, its cache layout key and the visible frame it gets back.
use std::sync::Arc;

use quantick_engine::Bar;

use crate::rebuild_cause::LayoutPart;
use crate::{DotScale, DotZoom, HeatmapProjection, LiveEdge, reserved_span_ms};

/// Quantize the price window before it keys the projection cache, so the sub-pixel
/// auto-fit wiggle of a live book does not force a re-projection. Snapped to ~1/500
/// of its own span; a cached frame is at most that far off vertically.
fn quantize_price(value: f64, span: f64) -> u64 {
    let step = (span / 500.0).max(f64::MIN_POSITIVE);
    ((value / step).round() * step).to_bits()
}

/// One visible, already-projected order-flow frame.
#[derive(Clone)]
pub struct VisibleOrderflow {
    pub projection: Arc<HeatmapProjection>,
    pub first_bar_index: usize,
    pub slot_count: usize,
    /// The market-time edge used to project this frame.
    pub live_edge: Option<LiveEdge>,
    /// Whether the frame was built over the newest bar of the series, so its
    /// newest book is the book at its live edge.
    pub on_newest_bar: bool,
    /// The rungs and size scales this frame's volume dots were built on;
    /// `None` when the frame holds no dots.
    pub volume_dots: Option<DotScale>,
    /// Accepted prints `projection` does not hold yet, beside it.
    pub tape_overlay: Option<Arc<crate::projection::TapeOverlay>>,
    /// Whether the projection's current book is still the book at the pane's
    /// clock: published `true`, answered again by the pane each frame in O(1)
    /// ([`PaneTape::complete_frame`](crate::pane_tape::PaneTape::complete_frame)).
    pub current_book_live: bool,
}

#[cfg(any(test, feature = "test-support"))]
impl VisibleOrderflow {
    /// A test frame of `slot_count` slots from bar 0 over `projection`: no
    /// lane, on the newest bar, its book live. Tests vary it with `..`.
    #[must_use]
    pub fn fixture(projection: Arc<HeatmapProjection>, slot_count: usize) -> Self {
        Self {
            projection,
            first_bar_index: 0,
            slot_count,
            live_edge: None,
            on_newest_bar: true,
            volume_dots: None,
            tape_overlay: None,
            current_book_live: true,
        }
    }
}

impl VisibleOrderflow {
    /// This frame on the tape's clock `edge`, where its dots are placed, so
    /// the painter moves the lane's book there too
    /// ([`LaneShift`](crate::projection::LaneShift)); itself when the frame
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
            .cells
            .iter()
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
    lane: bool,
    on_newest_bar: bool,
    // Compared after `quantize_price` (~1/500 of its span): real pans/zooms rebuild,
    // while the sub-pixel auto-fit wiggle reuses the cached frame, at most ~1/500 of
    // the span off vertically.
    price_low_bits: u64,
    price_high_bits: u64,
}

impl ProjectionLayout {
    /// Whether `other` differs from this layout only in which bars it shows.
    pub(super) fn same_rows_and_lane(&self, other: &Self) -> bool {
        self.lane == other.lane
            && self.price_low_bits == other.price_low_bits
            && self.price_high_bits == other.price_high_bits
    }

    /// The first part, in declaration order, `other` differs in.
    pub(super) fn changed_part(&self, other: &Self) -> Option<LayoutPart> {
        let Self {
            first_bar_index,
            slot_count,
            lane,
            on_newest_bar,
            price_low_bits,
            price_high_bits,
        } = *self;
        [
            (
                first_bar_index != other.first_bar_index,
                LayoutPart::FirstBar,
            ),
            (slot_count != other.slot_count, LayoutPart::SlotCount),
            (lane != other.lane, LayoutPart::Lane),
            (on_newest_bar != other.on_newest_bar, LayoutPart::NewestBar),
            (
                (price_low_bits, price_high_bits) != (other.price_low_bits, other.price_high_bits),
                LayoutPart::PriceRows,
            ),
        ]
        .into_iter()
        .find_map(|(differs, part)| differs.then_some(part))
    }

    #[must_use]
    pub fn new(
        first_bar_index: usize,
        slot_count: usize,
        lane: bool,
        on_newest_bar: bool,
        price_range: (f64, f64),
    ) -> Self {
        let price_span = price_range.1 - price_range.0;
        Self {
            first_bar_index,
            slot_count,
            lane,
            on_newest_bar,
            price_low_bits: quantize_price(price_range.0, price_span),
            price_high_bits: quantize_price(price_range.1, price_span),
        }
    }
}

/// Everything the projection needs from one chart frame, owned so it can cross
/// the worker channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionRequest {
    /// O(1) identity of the chart's current temporal bar partition.
    pub timeline_revision: u64,
    pub first_bar_index: usize,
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

impl ProjectionRequest {
    #[must_use]
    pub fn layout(&self) -> ProjectionLayout {
        ProjectionLayout::new(
            self.first_bar_index,
            self.closed.len() + usize::from(self.partial.is_some()),
            self.lane,
            self.on_newest_bar,
            self.price_range,
        )
    }
}

/// The series' typical bar duration a request carries, or failing that the
/// one its own closed bars suggest: what the lane's window is sized from.
pub(super) fn typical_bar_ms(request: &ProjectionRequest) -> i64 {
    request
        .lane_reference_ms
        .unwrap_or_else(|| reserved_span_ms(&request.closed))
}
