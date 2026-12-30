//! Price framing and the separate visible-bar reference for gutter inversion.
use crate::geometry::{PriceScale, price_window, tape_price_window};
use quantick_engine::Bar;
use rust_decimal::prelude::ToPrimitive as _;

/// Inputs shared by automatic framing and the gutter's flip threshold.
pub struct PriceAxisFit {
    pub native_tape: bool,
    pub tape_range: Option<(f64, f64)>,
    pub previous_auto: Option<(f64, f64)>,
    pub bounds: (f32, f32),
    pub tape_padding_px: f32,
}

impl PriceAxisFit {
    /// The native Tape frames its prints together with `visible`, the candles
    /// that stand beside it; ordinary charts fit their candles. Tape only
    /// passes the candles the beside view would show, so switching views
    /// never rescales the prices.
    pub fn resolve<'a>(
        &self,
        visible: impl Iterator<Item = &'a Bar> + Clone,
        partial: Option<&'a Bar>,
        newest: Option<&'a Bar>,
    ) -> Option<((f64, f64), f64)> {
        let (top, bottom) = self.bounds;
        let auto = if self.native_tape {
            let tape_range = PriceScale::auto_including(
                visible.clone(),
                partial,
                self.tape_range,
                top,
                bottom,
                0.0,
            )
            .map(|scale| scale.range())
            .or(self.tape_range);
            tape_price_window(
                tape_range,
                newest.and_then(|bar| bar.close.to_f64()),
                self.previous_auto,
                top,
                bottom,
                self.tape_padding_px,
            )
        } else {
            price_window(
                visible.clone(),
                partial,
                None,
                self.previous_auto,
                newest,
                top,
                bottom,
            )
        }?;
        let range = auto.range();
        let span = range.1 - range.0;
        let flip_span = if self.native_tape {
            price_window(visible, partial, Some(range), None, None, top, bottom).map_or(
                span,
                |bars| {
                    let (lo, hi) = bars.range();
                    (hi - lo).max(span)
                },
            )
        } else {
            span
        };
        Some((range, flip_span))
    }

    /// Resolve the price window over `slots` of `(prefix, closed, partial)`.
    pub fn resolve_window(
        &self,
        bars: (&[Bar], &[Bar], Option<&Bar>),
        slots: (usize, usize),
    ) -> Option<((f64, f64), f64)> {
        let (fit_prefix, fit_state, fit_partial) = window_slices(bars, slots);
        self.resolve(
            fit_prefix.iter().chain(fit_state),
            fit_partial,
            bars.2.or_else(|| bars.1.last()),
        )
    }
}

/// The candles' right edge beside the tape whose divider stands at `divider`
/// on a chart from `left`: the trail strip's left edge where
/// [`trail_strip`](crate::flow_band::trail_strip) stands a `strip_px` strip,
/// else the divider. The beside layout stops its candles there, and tape only
/// fits the candles that edge would hold ([`tape_only_candles_px`]).
#[must_use]
pub fn beside_candles_right(left: f32, divider: f32, strip_px: f32) -> f32 {
    let beside = Some(quantick_orderflow::LaneView::Beside);
    crate::flow_band::trail_strip(beside, left, Some(divider), strip_px)
        .map_or(divider, |(strip_left, _)| strip_left)
}

/// The candles' width in the beside view tape only returns to, on a chart
/// `chart_width` wide with a `strip_px` live strip: the tape back on its
/// reopening band (`LiveLaneStyle::reopened_beside_px`) and the strip on the
/// trail beside it. Tape only fits its prints with the candles this holds, so
/// both views share one price window.
#[must_use]
pub fn tape_only_candles_px(chart_width: f32, strip_px: f32) -> f32 {
    let band = quantick_orderflow::LiveLaneStyle::reopened_beside_px(chart_width);
    beside_candles_right(0.0, chart_width - band, strip_px).max(0.0)
}

/// The bars in slots `start..end` of the venue `prefix` followed by `closed`,
/// plus the forming `partial` if its slot falls in it. The window can straddle
/// both series, so it is two slices, chained where they are read rather than
/// copied into one every frame.
#[must_use]
pub fn window_slices<'a>(
    series: (&'a [Bar], &'a [Bar], Option<&'a Bar>),
    (start, end): (usize, usize),
) -> (&'a [Bar], &'a [Bar], Option<&'a Bar>) {
    let (prefix, closed, partial) = series;
    let closed_total = prefix.len() + closed.len();
    let (from, to) = (
        start.min(closed_total),
        end.min(closed_total).max(start.min(closed_total)),
    );
    let shift = |slot: usize| slot.saturating_sub(prefix.len());
    (
        &prefix[from.min(prefix.len())..to.min(prefix.len())],
        &closed[shift(from)..shift(to)],
        partial.filter(|_| closed_total >= start && closed_total < end),
    )
}

#[cfg(test)]
#[path = "price_axis_fit_tests.rs"]
mod price_axis_fit_tests;
