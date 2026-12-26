//! Compose an accepted tape suffix with an asynchronous published frame.
use super::{ProjectionRequest, VisibleOrderflow};
use crate::HeatmapConfig;
use crate::constants::PENDING_LANE_REFERENCE_MS;
use crate::projection::{
    DOT_WINDOW_LADDER_MS, DotZoom, PendingTape, PriceWindow, VolumeDots, into_lane_of, lane_relabel,
};
use crate::timeline::{BarTimeline, LiveEdge};
use std::sync::Arc;

/// What a pending frame is placed on: the request's live edge and timeline,
/// the tape's dot windows and the price window: the published frame's own,
/// so the suffix lands on the rows of the frame it joins (built past the
/// axis), else the request's.
struct PendingPlace {
    edge: LiveEdge,
    timeline: BarTimeline,
    dots: VolumeDots,
    prices: PriceWindow,
}

impl PendingPlace {
    fn of(
        pending: &PendingTape,
        config: &HeatmapConfig,
        request: &ProjectionRequest,
        published: Option<&VisibleOrderflow>,
    ) -> Option<Self> {
        let latest = pending.latest_ms()?;
        let reference_ms = request
            .lane_reference_ms
            .unwrap_or(PENDING_LANE_REFERENCE_MS);
        let edge = LiveEdge {
            now_ms: request.lane_now_ms.unwrap_or(latest).max(latest),
            window_ms: config.lane_window_ms(reference_ms),
            reference_ms,
            on_newest_bar: request.on_newest_bar,
        };
        let timeline = BarTimeline::from_bars(
            request.first_bar_index,
            &request.closed,
            request.partial.as_ref(),
            Some(edge),
        )
        .with_full_lane_coverage();
        let fallback = DotZoom {
            native_tape: true,
            tape_window_ms: DOT_WINDOW_LADDER_MS[0],
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: Vec::new(),
            tape_lead_share: 0.0,
        };
        let dots = VolumeDots::resolve(
            request
                .dot_zoom
                .as_ref()
                .filter(|zoom| zoom.native_tape)
                .unwrap_or(&fallback),
            &request.closed,
            request.partial.as_ref(),
        );
        let prices = match published.and_then(|frame| frame.projection.price_window) {
            Some(prices) => prices,
            None => PriceWindow::from_f64_range(request.price_range)?,
        };
        Some(Self {
            edge,
            timeline,
            dots,
            prices,
        })
    }
}

impl ProjectionRequest {
    /// The lead the view's pixels ask the tape's book for
    /// ([`DotZoom::tape_lead_ms`]), on the window resolved for `edge`.
    #[must_use]
    pub(super) fn tape_lead_ms(&self, edge: Option<LiveEdge>) -> i64 {
        edge.zip(self.dot_zoom.as_ref())
            .map_or(0, |(edge, zoom)| zoom.tape_lead_ms(edge.window_ms))
    }

    /// Whether that lead stops at its cap ([`DotZoom::tape_lead_capped`]).
    pub(super) fn tape_lead_capped(&self) -> bool {
        self.dot_zoom
            .as_ref()
            .is_some_and(crate::projection::DotZoom::tape_lead_capped)
    }

    /// Where the lane ends with `latest_ms` the newest recorded event: a native
    /// tape on the caller's clock, any other at that event, and either no later
    /// than a held window's cap. A native tape nobody looks at has no clock: it
    /// ends just past that event, so its book is one carried to NOW, wherever
    /// NOW is once it is painted.
    #[must_use]
    pub(super) fn lane_end_ms(&self, native_tape: bool, latest_ms: i64) -> i64 {
        let now_ms = if native_tape {
            (self.lane_now_ms).map_or(latest_ms + 1, |now| now.max(latest_ms))
        } else {
            latest_ms
        };
        self.lane_end_cap_ms.map_or(now_ms, |cap| now_ms.min(cap))
    }
}

impl VisibleOrderflow {
    /// Complete the tape without waiting for the book worker. Its next frame
    /// replaces the provisional attribution while preserving execution facts.
    pub fn with_pending_tape(
        pending: &PendingTape,
        config: &HeatmapConfig,
        request: &ProjectionRequest,
        published: Option<&Self>,
    ) -> Option<Self> {
        let place = PendingPlace::of(pending, config, request, published)?;
        Some(Self::completed(pending, config, request, published, &place))
    }

    /// [`Self::with_pending_tape`] for a painter that keeps the published
    /// tape ([`crate::projection::TapeDotMemory::project_sealed`]): a sealed
    /// published frame is kept as it is and the suffix travels beside it as the cells
    /// it touches ([`Self::tape_overlay`]), so a frame costs what the suffix touches.
    /// The complete frame is built only where the kept one would not draw the same tape.
    pub fn with_pending_overlay(
        pending: &PendingTape,
        config: &HeatmapConfig,
        request: &ProjectionRequest,
        published: Option<&Self>,
    ) -> Option<Self> {
        let place = PendingPlace::of(pending, config, request, published)?;
        let regions = place.timeline.region_count();
        if let Some(frame) = published.filter(|frame| {
            frame.live_edge.is_some()
                && frame.slot_count > 0
                && frame.projection.volume_dots
                && request
                    .dot_zoom
                    .as_ref()
                    .is_some_and(|zoom| zoom.native_tape)
        }) {
            let lanes = (frame.slot_count != regions).then_some((regions, frame.slot_count));
            let relabel = lane_relabel(regions, frame.slot_count);
            let now_x = place
                .timeline
                .live_now_position()
                .map(|position| position.normalized)
                .map(|x| if lanes.is_some() { relabel(x) } else { x });
            if now_x == frame.projection.live_now_x
                && let Some(overlay) = pending.overlay(
                    &frame.projection,
                    config,
                    &place.timeline,
                    place.prices,
                    &place.dots,
                    lanes,
                )
            {
                return Some(Self {
                    projection: Arc::clone(&frame.projection),
                    first_bar_index: frame.first_bar_index,
                    slot_count: frame.slot_count,
                    opens: Arc::clone(&frame.opens),
                    live_edge: Some(place.edge),
                    on_newest_bar: frame.on_newest_bar,
                    volume_dots: Some(place.dots.scale(config, request.price_range)),
                    book_from_ms: frame.book_from_ms,
                    recorded_from_ms: frame.recorded_from_ms,
                    tape_overlay: Some(Arc::new(overlay)),
                });
            }
        }
        Some(Self::completed(pending, config, request, published, &place))
    }

    fn completed(
        pending: &PendingTape,
        config: &HeatmapConfig,
        request: &ProjectionRequest,
        published: Option<&Self>,
        place: &PendingPlace,
    ) -> Self {
        let mut projection = pending.project(
            published.map(|frame| frame.projection.as_ref()),
            config,
            &place.timeline,
            place.prices,
            &place.dots,
        );
        // The published layers are normalized over the worker's bar slice; relabelling
        // them with this request's slice would shift them on every pan, zoom or new bar,
        // so the frame keeps that slice and the pending prints move into its lane.
        let regions = place.timeline.region_count();
        let (first_bar_index, slot_count, opens, on_newest_bar) = match published {
            Some(frame) if frame.live_edge.is_some() && frame.slot_count > 0 => {
                if frame.slot_count != regions {
                    into_lane_of(&mut projection, regions, frame.slot_count);
                }
                (
                    frame.first_bar_index,
                    frame.slot_count,
                    Arc::clone(&frame.opens),
                    frame.on_newest_bar,
                )
            }
            _ => (
                request.first_bar_index,
                regions,
                request.opens(),
                request.on_newest_bar,
            ),
        };
        Self {
            projection: Arc::new(projection),
            first_bar_index,
            slot_count,
            opens,
            live_edge: Some(place.edge),
            on_newest_bar,
            volume_dots: Some(place.dots.scale(config, request.price_range)),
            book_from_ms: published.and_then(|frame| frame.book_from_ms),
            recorded_from_ms: published.and_then(|frame| frame.recorded_from_ms),
            tape_overlay: None,
        }
    }

    /// The projection this frame stands for: the published one with every
    /// pending print placed on it where the tape travels as an overlay, built
    /// on first use. The painter never needs it; any other reader does.
    #[must_use]
    pub fn tape_projection(&self) -> &crate::projection::HeatmapProjection {
        self.tape_overlay
            .as_deref()
            .map_or(&self.projection, crate::projection::TapeOverlay::projection)
    }
}
