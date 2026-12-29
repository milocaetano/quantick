//! The values [`ChartPane::draw_chart`](super::ChartPane::draw_chart)
//! resolves before any layer goes down, each computed once by a named stage:
//! [`FrameStart`] (what the opening writes decided), [`FrameLayout`] (the
//! rects, the live lane and the visible slot range), the [`DrawFrame`] that
//! [`FrameLayout::resolve`] builds from the series and the price scale, and
//! [`CandleDress`] (how the candles are laid out for the footprint style
//! that will actually paint).
//!
//! Every one is a plain value or a borrow the frame already holds: nothing
//! here allocates, and nothing reads the pane past the fields it is handed.

use eframe::egui;
use quantick_engine::{Bar, BarFootprint};
use quantick_ui_model::pane::LIVE_LADDER_REFRESH_S;

use crate::orderflow_view::LiveLane;
use crate::plot_area::PlotAreas;
use crate::style::CandleStyle;
use quantick_orderflow::LaneSide;

use super::PaneChrome;
use super::PaneFootprint;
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

/// Snapshot the forming bar's ladder at ~10 Hz rather than per print;
/// between snapshots the drawn numbers hold still. Taken with the
/// accumulation switch, because it has two consumers — the footprint layer
/// and the range-profile drawings — and each reading the live ladder on its
/// own cadence would show two different bars.
pub(super) fn snapshot_live_ladder(
    footprint: &mut PaneFootprint,
    partial_ladder: Option<&BarFootprint>,
    closed_total: usize,
    now: f64,
) {
    match partial_ladder {
        Some(partial_ladder) => {
            let stale = footprint
                .live
                .as_ref()
                .is_none_or(|(taken, snapshot_slot, _)| {
                    *snapshot_slot != closed_total || now - *taken >= LIVE_LADDER_REFRESH_S
                });
            if stale {
                footprint.live = Some((now, closed_total, partial_ladder.clone()));
                footprint.live_version = footprint.live_version.wrapping_add(1);
            }
        }
        None => {
            if footprint.live.take().is_some() {
                footprint.live_version = footprint.live_version.wrapping_add(1);
            }
        }
    }
}

/// The forming bar's snapshotted ladder, as both of its consumers read it.
pub(super) fn live_ladder(footprint: &PaneFootprint) -> Option<&BarFootprint> {
    footprint.live.as_ref().map(|(_, _, ladder)| ladder)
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

/// Both bar series the frame reads: the venue prefix, the engine's closed
/// bars and the forming one.
#[derive(Clone, Copy)]
pub(super) struct Series<'a> {
    pub(super) prefix: &'a [Bar],
    pub(super) closed: &'a [Bar],
    pub(super) partial: Option<&'a Bar>,
}

impl<'a> Series<'a> {
    pub(super) fn of(series: &'a quantick_session::series::PaneSeries) -> Self {
        Self {
            prefix: series.history_prefix.as_slice(),
            closed: series.state.bars(),
            partial: series.state.partial(),
        }
    }
}

impl FrameLayout {
    /// The width the live lane takes off the chart's right edge, `0` without
    /// one.
    pub(super) fn lane_width_px(&self) -> f32 {
        if self.tape_only {
            self.chart_rect.width()
        } else {
            self.live_lane.map_or(
                self.chart_rect.right() - self.history_rect.right(),
                |lane| lane.width_px,
            )
        }
    }

    /// Auto-fit the pane's price range and flip span. `None` when nothing yields a scale.
    pub(super) fn fit_price(
        &self,
        series: Series<'_>,
        tape_range: Option<(f64, f64)>,
        last_auto_range: Option<(f64, f64)>,
    ) -> Option<((f64, f64), f64)> {
        let bars = (series.prefix, series.closed, series.partial);
        let (fit_prefix, fit_state, fit_partial) =
            quantick_chart::price_axis_fit::window_slices(bars, self.fit_slots);
        let newest = series.partial.or_else(|| series.closed.last());
        quantick_chart::price_axis_fit::PriceAxisFit {
            native_tape: self.native_tape,
            tape_range,
            previous_auto: last_auto_range,
            bounds: {
                let tape = self.areas.side_rect(LaneSide::Tape);
                let own = if self.native_tape {
                    tape
                } else {
                    self.chart_rect
                };
                (own.top(), own.bottom())
            },
            tape_padding_px: self.tape_padding_px,
        }
        .resolve(fit_prefix.iter().chain(fit_state), fit_partial, newest)
    }

    /// The [`DrawFrame`] over `series` using `scale`.
    pub(super) fn draw_frame<'a>(
        &'a self,
        painter: &'a egui::Painter,
        series: Series<'a>,
        scale: crate::chart::PriceScale,
        canvas_background: egui::Color32,
    ) -> DrawFrame<'a> {
        let bars = (series.prefix, series.closed, series.partial);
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
            prefix: series.prefix,
            closed: series.closed,
            partial: series.partial,
            partial_visible,
            visible_prefix,
            visible_state,
            canvas_background,
            view: self.view,
            cw: self.cw,
        }
    }
}

/// How the candles sit under the footprint this frame: the body's
/// half-width, the lane a sidebar candle keeps, the half-width the ladder's
/// content spans, and the faded style the layer leaves the candle in.
pub(super) struct CandleDress {
    pub(super) half: f32,
    pub(super) candle_lane: f32,
    pub(super) content_half: f32,
    pub(super) faded: Option<CandleStyle>,
}

impl CandleDress {
    /// How the candle behaves under the footprint is the *style's* answer,
    /// not the frame's: a style that draws inside the candle needs its
    /// interior, and one that draws in a box beside it needs the candle out
    /// of the way entirely. With the layer off, candles are untouched at any
    /// zoom.
    pub(super) fn resolve(
        footprint: &PaneFootprint,
        chrome: &PaneChrome<'_>,
        paints: bool,
        cw: f32,
        text_width_scale: f32,
    ) -> Self {
        let half = chrome.style.candles.body_half_width(cw);
        // The style that will actually draw, not the one that was asked for:
        // a style below its own zoom floor hands over, and the candle must be
        // laid out for whichever one paints. Asking the requested style put a
        // sidebar lane under a style that draws full width.
        let config = footprint.config.resolve(chrome.footprint);
        let footprint_style = footprint.lod.effective_style(config.style);
        let treatment = footprint_style.candle_treatment();
        // The lane a sidebar candle keeps at the left of its slot, and the
        // style the layer leaves the candle in. Both from one function, whose
        // whole point is that they answer to `paints` and never to the
        // accumulation switch — see `candle_dressing`.
        let (candle_lane, faded) = quantick_stores::footprint_presentation::candle_dressing(
            paints,
            treatment,
            cw,
            config.body_fade_end_px() * text_width_scale,
            chrome.style.candles,
        );
        // The half-width the footprint's content actually spans. The lane is
        // cut out of *this*, so the candle placed beside it has to be measured
        // from the same edge — measuring from the candle's own body width put
        // it inside the box the lane was reserved next to, where the opaque
        // plate then painted straight over it.
        let content_half = treatment.content_half_width(cw, half);
        Self {
            half,
            candle_lane,
            content_half,
            faded,
        }
    }
}
