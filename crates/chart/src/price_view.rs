//! Manual price-axis control (vertical pan, zoom and orientation).
//!
//! By default the price axis auto-fits the visible bars. A vertical drag (pan)
//! or a gutter drag (zoom) switches it to an explicit `(lo, hi)` range that
//! holds as new bars arrive until reset. The view also owns which way up the
//! chart is: an expanding drag past [`FLIP_SPAN_FACTOR`] or the axis menu's
//! "Inverted chart" toggle flips it. Whether the drag may flip at all is the
//! pane's "Flip on drag" choice ([`PriceView::flips_on_drag`]).

pub use crate::constants::{FLIP_REARM_FRACTION, FLIP_SPAN_FACTOR, LIVE_EDGE_FRACTION};
use crate::geometry::PriceScale;
use quantick_chart_interaction::pane_axis::ScaleAction;
use quantick_chart_interaction::trade_display::TradeDisplay;
use quantick_engine::Bar;
use rust_decimal::prelude::ToPrimitive as _;

/// The vertical price view: auto-fit or a manual price range, either way up.
#[derive(Debug, Clone, Copy)]
pub struct PriceView {
    /// `Some((lo, hi))` when the user has taken manual control; `None` auto-fits.
    manual: Option<(f64, f64)>,
    /// Upside down: low prices at the top of the pane.
    inverted: bool,
    /// A drag flip just happened and the span still sits at the threshold:
    /// further expanding drags do nothing until a real contraction re-arms
    /// the flip ([`FLIP_REARM_FRACTION`]).
    flip_parked: bool,
    /// An expanding gutter drag past the threshold flips the chart; off, the
    /// drag is a plain zoom ([`Self::drag_flip_span`]).
    flip_on_drag: bool,
    /// Which closed trades the pane paints; persisted as pane settings.
    trades: TradeDisplay,
    /// The manual range came from a return to live ([`Self::centre_on`]) and
    /// no trader framing since: only such a frame slides with the last price.
    follows_last: bool,
}

impl Default for PriceView {
    fn default() -> Self {
        Self {
            manual: None,
            inverted: false,
            flip_parked: false,
            flip_on_drag: true,
            trades: TradeDisplay::default(),
            follows_last: false,
        }
    }
}

impl PriceView {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A pane's view as it opens: the flow pane zooms far out on a drag
    /// (to read resting liquidity) where a context pane flips.
    #[must_use]
    pub fn for_pane(flow: bool) -> Self {
        Self {
            flip_on_drag: !flow,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn is_auto(&self) -> bool {
        self.manual.is_none()
    }

    /// Explicit price framing, independent of whether a first auto-fit exists.
    #[must_use]
    pub fn manual_range(&self) -> Option<(f64, f64)> {
        self.manual
    }

    /// Set an exact finite price range, preserving orientation.
    pub fn set_manual_range(&mut self, low: f64, high: f64) -> bool {
        if !low.is_finite() || !high.is_finite() || low >= high || !(high - low).is_finite() {
            return false;
        }
        self.manual = Some((low, high));
        self.follows_last = false;
        true
    }

    /// Frame `price` at mid-height: a manual range centred on it, its
    /// half-span the farther of `auto`'s bounds from it, so every bar the
    /// auto-fit holds stays on the axis. Orientation is kept: the middle is
    /// the middle either way up. `false`, and nothing moves, when the price
    /// or the fit is not finite or leaves no span to frame.
    pub fn centre_on(&mut self, price: f64, auto: (f64, f64)) -> bool {
        let finite = [price, auto.0, auto.1]
            .iter()
            .all(|value| value.is_finite());
        let half = (price - auto.0).abs().max((auto.1 - price).abs());
        let framed = finite && half > 0.0 && self.set_manual_range(price - half, price + half);
        self.follows_last |= framed;
        framed
    }

    /// Let the manual frame follow the last price as [`Self::centre_on`]'s
    /// does, where it stands: the tape's double click back to live, which
    /// leaves the frame where the trader put it until the price nears an edge.
    pub fn follow_last(&mut self) {
        self.follows_last = self.manual.is_some();
    }

    /// Slide a frame [`Self::centre_on`] or [`Self::follow_last`] set, span unchanged, just far enough
    /// that `price` sits at least [`LIVE_EDGE_FRACTION`] of the span inside
    /// either edge: a live view keeps its last price on screen without
    /// recentring it. Auto-fit already holds every visible bar, and a frame
    /// the trader set, panned or zoomed is theirs, so both are left alone.
    /// Answers whether the range moved; a non-finite price moves nothing.
    pub fn keep_in_view(&mut self, price: f64) -> bool {
        let followed = self.follows_last && price.is_finite();
        let Some((lo, hi)) = self.manual.filter(|_| followed) else {
            return false;
        };
        let edge = (hi - lo) * LIVE_EDGE_FRACTION;
        let shift = if price > hi - edge {
            price - (hi - edge)
        } else if price < lo + edge {
            price - (lo + edge)
        } else {
            return false;
        };
        self.manual = Some((lo + shift, hi + shift));
        true
    }

    /// The frame's live framing of `newest`'s close, the series' last price:
    /// [`Self::centre_on`] it when a return to live asked (`centre`), else
    /// [`Self::keep_in_view`] while the pane shows live (`live`). Answers
    /// whether the range moved; `false` without a bar.
    pub fn follow(
        &mut self,
        centre: bool,
        live: bool,
        newest: Option<&Bar>,
        auto: (f64, f64),
    ) -> bool {
        let Some(price) = newest.and_then(|bar| bar.close.to_f64()) else {
            return false;
        };
        (centre && self.centre_on(price, auto)) || (live && self.keep_in_view(price))
    }

    #[must_use]
    pub fn is_inverted(&self) -> bool {
        self.inverted
    }

    /// Turn the chart upside down, or back. The one named door to the
    /// orientation: the axis menu's checkbox, the drag crossing the flip
    /// threshold ([`Self::drag_zoom`]) and the `QUANTICK_INVERTED` hook all
    /// pass through here.
    pub fn set_inverted(&mut self, inverted: bool) {
        self.inverted = inverted;
    }

    /// The pane's "Show trades" choice.
    #[must_use]
    pub fn trades(&self) -> TradeDisplay {
        self.trades
    }

    pub fn trades_mut(&mut self) -> &mut TradeDisplay {
        &mut self.trades
    }

    /// Whether an expanding gutter drag past the threshold flips the chart.
    #[must_use]
    pub fn flips_on_drag(&self) -> bool {
        self.flip_on_drag
    }

    /// The axis menu's "Flip on drag" row: let the gutter drag flip the
    /// chart, or make it a plain zoom. Orientation is left as it stands.
    /// Answers whether the choice moved.
    pub fn set_flip_on_drag(&mut self, on: bool) -> bool {
        let moved = self.flip_on_drag != on;
        self.flip_on_drag = on;
        moved
    }

    /// The flip span the price gutter hands its drag: the frame's `fitted`
    /// span, else `auto`'s, while this view flips on drag and a fit exists;
    /// otherwise `None`, which makes the drag a plain zoom with no flip and
    /// no ceiling.
    #[must_use]
    pub fn drag_flip_span(&self, auto: Option<(f64, f64)>, fitted: Option<f64>) -> Option<f64> {
        let auto = auto.filter(|_| self.flip_on_drag);
        auto.map(|(lo, hi)| fitted.unwrap_or(hi - lo))
    }

    /// The `(lo, hi)` range to display: the manual range if set, else `auto`.
    #[must_use]
    pub fn resolve(&self, auto: (f64, f64)) -> (f64, f64) {
        self.manual.unwrap_or(auto)
    }

    /// The frame's price→pixel mapping in one call: the resolved range over
    /// `[top, bottom]`, carrying this view's orientation — so no caller can
    /// rebuild the scale and forget the chart is upside down.
    #[must_use]
    pub fn scale(&self, auto: (f64, f64), top: f32, bottom: f32) -> PriceScale {
        let (lo, hi) = self.resolve(auto);
        PriceScale::from_range(lo, hi, top, bottom).with_inverted(self.inverted)
    }

    /// Return to auto-fitting the visible bars. Framing only: orientation is a
    /// standing choice with doors of its own, and a reset that also turned the
    /// chart over would make the panic gesture mean two things at once.
    pub fn reset(&mut self) {
        self.manual = None;
    }

    /// Forget everything measured against the bars on screen (the manual
    /// range and a parked flip) for a series that starts over. Orientation
    /// and "Flip on drag" are the trader's standing choices about the view,
    /// not about these bars, so they stay.
    pub fn forget_framing(&mut self) {
        self.manual = None;
        self.flip_parked = false;
    }

    /// Execute one axis or pane-body scale gesture resolved by `pane_axis`.
    pub fn apply_scale(&mut self, action: ScaleAction) {
        match action {
            ScaleAction::Reset => self.reset(),
            ScaleAction::Zoom {
                factor,
                auto,
                flip_span: Some(span),
            } => self.drag_zoom_against(factor, auto, span),
            ScaleAction::Zoom { factor, auto, .. } => self.zoom(factor, auto),
            ScaleAction::Pan {
                delta,
                height,
                auto,
            } => self.pan_pixels(delta, height, auto),
        }
    }

    /// Pan the price window by `delta` price units (shifts both bounds), taking
    /// manual control from the current resolved range.
    pub fn pan(&mut self, delta: f64, auto: (f64, f64)) {
        if delta == 0.0 || !delta.is_finite() {
            return;
        }
        let (lo, hi) = self.resolve(auto);
        self.manual = Some((lo + delta, hi + delta));
        self.follows_last = false;
    }

    /// Pan by a screen drag instead of a price delta: positive `delta_px`
    /// drags the picture down. The pixel→price conversion flips with the
    /// orientation, so the candles follow the pointer whichever way up the
    /// chart is.
    pub fn pan_screen(&mut self, delta_px: f64, price_per_px: f64, auto: (f64, f64)) {
        let sign = if self.inverted { -1.0 } else { 1.0 };
        self.pan(delta_px * price_per_px * sign, auto);
    }

    /// Pan the current resolved price window by a screen displacement.
    /// The caller supplies its plot height; an unlaid-out plot cannot move.
    pub fn pan_pixels(&mut self, delta_px: f64, height: f64, auto: (f64, f64)) {
        if delta_px != 0.0 && height > 1.0 {
            let (lo, hi) = self.resolve(auto);
            self.pan_screen(delta_px, (hi - lo) / height, auto);
        }
    }

    /// The canvas drag's vertical part: [`Self::pan_pixels`], but only a
    /// `price` drag (one that set off up or down) is the trader framing the
    /// price. A time pan's wobble keeps a followed frame following, and from
    /// auto-fit, which a live view already follows, arms the frame it makes,
    /// so the last price stays on screen while live.
    pub fn pan_drag(&mut self, delta_px: f64, height: f64, auto: (f64, f64), price: bool) {
        let follows = !price && (self.follows_last || self.is_auto());
        self.pan_pixels(delta_px, height, auto);
        self.follows_last |= follows && !self.is_auto();
    }

    /// Zoom the price span by `factor` around its centre: `> 1` expands the span
    /// (smaller candles), `< 1` compresses it (bigger candles).
    pub fn zoom(&mut self, factor: f64, auto: (f64, f64)) {
        if factor <= 0.0 || !factor.is_finite() {
            return;
        }
        let (lo, hi) = self.resolve(auto);
        let center = f64::midpoint(lo, hi);
        let half = ((hi - lo) / 2.0 * factor).max(1e-9);
        self.manual = Some((center - half, center + half));
        self.follows_last = false;
    }

    /// [`Self::zoom`] for the gutter drag: expanding to [`FLIP_SPAN_FACTOR`]
    /// auto-fit spans flips the chart upside down instead of shrinking it
    /// further.
    ///
    /// An expanding drag walks *up to* the threshold, never through, so the
    /// flip lands where nothing legible is left to mirror. After a flip the
    /// boundary is parked until a real contraction re-arms it
    /// ([`FLIP_REARM_FRACTION`]), so a tremor cannot strobe the orientation. A
    /// window some other gesture already pushed wider (the wheel has no
    /// ceiling) keeps its span and only turns over.
    pub fn drag_zoom(&mut self, factor: f64, auto: (f64, f64)) {
        self.drag_zoom_against(factor, auto, auto.1 - auto.0);
    }

    /// [`Self::drag_zoom`] with the threshold counted in `reference_span`s
    /// rather than in `auto`'s: an axis fitted to something narrower than
    /// the bars — a few recent prints — still flips only once the bars are
    /// flat.
    pub fn drag_zoom_against(&mut self, factor: f64, auto: (f64, f64), reference_span: f64) {
        if factor <= 0.0 || !factor.is_finite() {
            return;
        }
        // The boundary zone: from 99% of the threshold the chart is equally
        // flat, so this band is both where a drag flips and what a contraction
        // must leave to re-arm; it also catches a span parked one ulp short.
        let flip_zone = reference_span * FLIP_SPAN_FACTOR * FLIP_REARM_FRACTION;
        if factor <= 1.0 || reference_span <= 0.0 {
            // Contracting: a plain zoom — and once the span drops back out
            // of the boundary zone, the next crossing may flip again.
            self.zoom(factor, auto);
            if reference_span > 0.0 {
                let (lo, hi) = self.resolve(auto);
                if hi - lo < flip_zone {
                    self.flip_parked = false;
                }
            }
            return;
        }
        let (lo, hi) = self.resolve(auto);
        let span = hi - lo;
        if span >= flip_zone {
            if !self.flip_parked {
                self.inverted = !self.inverted;
                self.flip_parked = true;
            }
            return;
        }
        let flip_span = reference_span * FLIP_SPAN_FACTOR;
        self.zoom(factor.min(flip_span / span), auto);
    }
}

#[cfg(test)]
#[path = "price_view_tests.rs"]
mod price_view_tests;
