//! The values [`ChartPane::draw_chart`](super::ChartPane::draw_chart)
//! resolves before any layer goes down, each computed once by a named stage:
//! [`FrameStart`] (what the opening writes decided), [`FrameLayout`] (the
//! rects, the live lane and the visible slot range), the [`DrawFrame`] that
//! [`FrameLayout::resolve`] builds from the series and the price scale.
//!
//! Every one is a plain value or a borrow the frame already holds: nothing
//! here allocates, and nothing reads the pane past the fields it is handed.

use eframe::egui;
use quantick_engine::Bar;

use crate::orderflow_view::LiveLane;
use crate::plot_area::PlotAreas;
use quantick_orderflow::LaneSide;

use super::draw_frame::DrawFrame;

/// What the frame's opening writes decided, for the stages after them.
pub(super) struct FrameStart {
    pub(super) canvas_background: egui::Color32,
    /// The footprint layer is unavailable on this feed.
    pub(super) footprint_blocked: bool,
    /// The footprint layer will paint — which is not the same as the
    /// ladders accumulating: a range profile turns those on alone.
    pub(super) footprint_paints: bool,
    /// The per-candle summary paints, whichever switch asked for it.
    pub(super) candle_aggression: bool,
}

/// Whether the window holds no bar at all — a scale still exists (see
/// [`FrameLayout::resolve`]), and the chrome says why the canvas is empty.
pub(super) fn nothing_in_view(frame: &DrawFrame<'_>) -> bool {
    frame.visible_prefix.is_empty()
        && frame.visible_state.is_empty()
        && frame.partial_visible.is_none()
}

/// The frame's geometry once the viewport is clamped: the plot split, the
/// live lane beside the candles and the slots in view. Computed by
/// `ChartPane::lay_out`, read by every stage after it.
pub(super) struct FrameLayout {
    pub(super) areas: PlotAreas,
    pub(super) chart_rect: egui::Rect,
    /// The candles' own pane: the chart rect left of the lane divider.
    pub(super) history_rect: egui::Rect,
    pub(super) live_lane: Option<LiveLane>,
    pub(super) total: usize,
    pub(super) closed_total: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    /// The slots the price axis fits: `start..end`, or in tape only the ones
    /// the candles would show beside the tape, so both views fit one window.
    pub(super) fit_slots: (usize, usize),
    /// The candle view this frame reads ([`quantick_session::pane_core::PaneCore::shown_viewport`]).
    pub(super) view: crate::viewport::Viewport,
    /// One slot's width in pixels, read after the clamp.
    pub(super) cw: f32,
    /// Where the indicator panes' vertical guide goes: the pointer's x while
    /// it is over the chart.
    pub(super) indicator_guide_x: Option<f32>,
    /// The pane shows the tape alone: no candles, the tape full width.
    pub(super) tape_only: bool,
    /// The native tape fits the one price axis, padded by `tape_padding_px`.
    pub(super) native_tape: bool,
    pub(super) tape_padding_px: f32,
}

impl FrameLayout {
    /// The width the live lane takes off the chart's right edge, `0` without one.
    pub(super) fn lane_width_px(&self) -> f32 {
        if self.tape_only {
            return self.chart_rect.width();
        }
        let fallback = self.chart_rect.right() - self.history_rect.right();
        self.live_lane.map_or(fallback, |lane| lane.width_px)
    }

    /// Auto-fit the pane's price range and flip span. `None` when nothing yields a scale.
    pub(super) fn fit_price(
        &self,
        bars: (&[Bar], &[Bar], Option<&Bar>),
        tape_range: Option<(f64, f64)>,
        previous_auto: Option<(f64, f64)>,
    ) -> Option<((f64, f64), f64)> {
        let own = if self.native_tape {
            self.areas.side_rect(LaneSide::Tape)
        } else {
            self.chart_rect
        };
        quantick_chart::price_axis_fit::PriceAxisFit {
            native_tape: self.native_tape,
            tape_range,
            previous_auto,
            bounds: (own.top(), own.bottom()),
            tape_padding_px: self.tape_padding_px,
        }
        .resolve_window(bars, self.fit_slots)
    }

    /// The [`DrawFrame`] over `bars` using `scale`.
    pub(super) fn draw_frame<'a>(
        &'a self,
        painter: &'a egui::Painter,
        bars: (&'a [Bar], &'a [Bar], Option<&'a Bar>),
        scale: crate::chart::PriceScale,
        canvas_background: egui::Color32,
    ) -> DrawFrame<'a> {
        let (visible_prefix, visible_state, partial_visible) =
            quantick_chart::price_axis_fit::window_slices(bars, (self.start, self.end));
        DrawFrame {
            painter,
            areas: &self.areas,
            chart_rect: self.chart_rect,
            history_rect: self.history_rect,
            right: self.history_rect.right(),
            total: self.total,
            start: self.start,
            end: self.end,
            closed_start: self.start.min(self.closed_total),
            closed_total: self.closed_total,
            scale,
            prefix: bars.0,
            closed: bars.1,
            partial: bars.2,
            partial_visible,
            visible_prefix,
            visible_state,
            canvas_background,
            view: self.view,
            cw: self.cw,
        }
    }
}
