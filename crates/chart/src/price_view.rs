//! Manual price-axis control (vertical pan, zoom and orientation).
//!
//! By default the price axis auto-fits the visible bars. A vertical drag (pan)
//! or a gutter drag (zoom) switches it to an explicit `(lo, hi)` range that
//! holds as new bars arrive until reset. The view also owns which way up the
//! chart is: an expanding drag past [`FLIP_SPAN_FACTOR`] or the axis menu's
//! "Inverted chart" toggle flips it. Whether the drag may flip at all is the
//! pane's "Flip on drag" choice ([`PriceView::flips_on_drag`]).

pub use crate::constants::{FLIP_REARM_FRACTION, FLIP_SPAN_FACTOR};
use crate::geometry::PriceScale;
use quantick_chart_interaction::pane_axis::ScaleAction;
use quantick_engine::Bar;
use quantick_workspace::workspace_recipe::FLOW_PANE;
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
}

impl Default for PriceView {
    fn default() -> Self {
        Self {
            manual: None,
            inverted: false,
            flip_parked: false,
            flip_on_drag: true,
        }
    }
}

impl PriceView {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A pane's view as it opens: the flow pane, or a context pane, with
    /// each pane switch at its default there ([`crate::pane_switch`]).
    #[must_use]
    pub fn for_pane(flow: bool) -> Self {
        let index = FLOW_PANE + usize::from(!flow);
        let mut view = Self::default();
        let nothing_kept = quantick_workspace::workspace_recipe::WorkspaceRecipe::default();
        crate::pane_switch::apply(
            &nothing_kept,
            index,
            &mut view,
            crate::pane_switch::PANE_SWITCHES,
        );
        view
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
        finite && half > 0.0 && self.set_manual_range(price - half, price + half)
    }

    /// [`Self::centre_on`] the close of `newest`, the series' last price;
    /// `false` without a bar.
    pub fn centre_on_close(&mut self, newest: Option<&Bar>, auto: (f64, f64)) -> bool {
        newest
            .and_then(|bar| bar.close.to_f64())
            .is_some_and(|price| self.centre_on(price, auto))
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
mod tests {
    use super::*;

    const AUTO: (f64, f64) = (100.0, 110.0);

    #[test]
    fn auto_by_default() {
        let v = PriceView::new();
        assert!(v.is_auto());
        assert!(!v.is_inverted());
        assert_eq!(v.resolve(AUTO), AUTO);
    }

    #[test]
    fn pan_shifts_both_bounds_and_takes_manual_control() {
        let mut v = PriceView::new();
        v.pan(5.0, AUTO); // shift up by 5
        assert!(!v.is_auto());
        assert_eq!(v.resolve(AUTO), (105.0, 115.0));

        // A different auto range is now ignored — the manual range holds.
        assert_eq!(v.resolve((200.0, 210.0)), (105.0, 115.0));
    }

    #[test]
    fn zoom_scales_span_around_center() {
        let mut v = PriceView::new();
        // center 105, span 10. factor 2 -> span 20 -> (95, 115).
        v.zoom(2.0, AUTO);
        assert_eq!(v.resolve(AUTO), (95.0, 115.0));

        // factor 0.5 from the current (95,115): center 105, span 20 -> 10 -> (100,110).
        v.zoom(0.5, AUTO);
        let (lo, hi) = v.resolve(AUTO);
        assert!((lo - 100.0).abs() < 1e-9 && (hi - 110.0).abs() < 1e-9);
    }

    #[test]
    fn reset_returns_to_auto() {
        let mut v = PriceView::new();
        v.pan(5.0, AUTO);
        v.reset();
        assert!(v.is_auto());
        assert_eq!(v.resolve(AUTO), AUTO);
    }

    #[test]
    fn degenerate_inputs_are_ignored() {
        let mut v = PriceView::new();
        v.pan(f64::NAN, AUTO);
        v.zoom(0.0, AUTO);
        v.zoom(-1.0, AUTO);
        v.drag_zoom(0.0, AUTO);
        v.drag_zoom(f64::NAN, AUTO);
        assert!(v.is_auto(), "no-op operations don't take manual control");
        assert!(!v.is_inverted(), "no-op operations don't flip");
    }

    #[test]
    fn drag_zoom_below_the_threshold_is_a_zoom() {
        let mut v = PriceView::new();
        v.drag_zoom(2.0, AUTO);
        assert!(!v.is_inverted());
        assert_eq!(v.resolve(AUTO), (95.0, 115.0));
    }

    #[test]
    fn the_drag_flattens_to_the_threshold_and_flips_on_the_next_pull() {
        let mut v = PriceView::new();
        // One violent flick: capped at the 40-auto-span threshold (400),
        // still upright — the chart flattens first, whatever the speed.
        v.drag_zoom(1000.0, AUTO);
        assert!(!v.is_inverted());
        let (lo, hi) = v.resolve(AUTO);
        assert!(
            ((hi - lo) - 400.0).abs() < 1e-9,
            "capped at the threshold: {lo}..{hi}"
        );
        // The next expanding increment is the flip, keeping the span.
        v.drag_zoom(1.01, AUTO);
        assert!(v.is_inverted());
        assert_eq!(v.resolve(AUTO), (lo, hi));
    }

    #[test]
    fn a_wider_reference_moves_the_threshold_out_with_it() {
        let mut v = PriceView::new();
        // The axis fits 10 wide, the bars 50: 400 is flat for the axis's
        // fit, not for the bars, so the drag keeps shrinking them.
        v.drag_zoom_against(1000.0, AUTO, 50.0);
        let (lo, hi) = v.resolve(AUTO);
        assert!(!v.is_inverted());
        assert!(
            ((hi - lo) - 2000.0).abs() < 1e-9,
            "capped at forty reference spans: {lo}..{hi}"
        );
        v.drag_zoom_against(1.01, AUTO, 50.0);
        assert!(v.is_inverted());
    }

    #[test]
    fn the_opposite_drag_flips_back() {
        let mut v = PriceView::new();
        v.drag_zoom(1000.0, AUTO);
        v.drag_zoom(1.01, AUTO);
        assert!(v.is_inverted());
        // The gesture carries on: the mirrored sense contracts, growing the
        // upside-down chart and re-arming the flip.
        v.drag_zoom(0.5, AUTO);
        // The way back expands to the threshold again — the first crossing
        // only flattens, the next pull turns it upright.
        v.drag_zoom(1000.0, AUTO);
        assert!(v.is_inverted(), "the first crossing only flattens");
        v.drag_zoom(1.01, AUTO);
        assert!(!v.is_inverted());
    }

    #[test]
    fn a_tremor_at_the_boundary_cannot_strobe_the_orientation() {
        let mut v = PriceView::new();
        v.drag_zoom(1000.0, AUTO);
        v.drag_zoom(1.01, AUTO); // flip, parked
        assert!(v.is_inverted());
        // ±1px of hand tremor at the parked boundary: expanding pixels find
        // the flip parked, and a 1px contraction stays inside the re-arm
        // band — the chart must not turn over again.
        for _ in 0..10 {
            v.drag_zoom((1.0 / 150.0_f64).exp(), AUTO);
            v.drag_zoom((-1.0 / 150.0_f64).exp(), AUTO);
            assert!(v.is_inverted(), "still upside down");
        }
        // A real contraction re-arms; the next crossing flips back.
        v.drag_zoom(0.9, AUTO);
        v.drag_zoom(1000.0, AUTO);
        v.drag_zoom(1.01, AUTO);
        assert!(!v.is_inverted());
    }

    #[test]
    fn a_span_the_wheel_pushed_past_the_threshold_flips_without_jumping() {
        let mut v = PriceView::new();
        // The wheel zooms without flipping — even far past the threshold.
        v.zoom(60.0, AUTO);
        assert!(!v.is_inverted());
        let before = v.resolve(AUTO);
        // The next expanding drag flips, keeping the span it found.
        v.drag_zoom(1.01, AUTO);
        assert!(v.is_inverted());
        assert_eq!(v.resolve(AUTO), before, "no snap back to the threshold");
    }

    #[test]
    fn a_contracting_drag_never_flips() {
        let mut v = PriceView::new();
        v.zoom(60.0, AUTO); // wider than the threshold already
        v.drag_zoom(0.5, AUTO);
        assert!(!v.is_inverted());
    }

    #[test]
    fn reset_keeps_orientation() {
        let mut v = PriceView::new();
        v.set_inverted(true);
        v.pan(5.0, AUTO);
        v.reset();
        assert!(v.is_auto());
        assert!(v.is_inverted(), "auto-fit is framing, not orientation");
    }

    #[test]
    fn pan_screen_follows_the_pointer_either_way_up() {
        let mut v = PriceView::new();
        // Normal: dragging the picture down means higher prices enter from
        // the top — the window shifts up.
        v.pan_screen(10.0, 1.0, AUTO);
        assert_eq!(v.resolve(AUTO), (110.0, 120.0));

        let mut v = PriceView::new();
        v.set_inverted(true);
        // Inverted, the same downward drag shifts the window the other way.
        v.pan_screen(10.0, 1.0, AUTO);
        assert_eq!(v.resolve(AUTO), (90.0, 100.0));
    }

    /// The canvas double click: the last price at mid-height, every bar of
    /// the auto-fit still on the axis — inside the view, above it or below.
    #[test]
    fn centre_on_puts_the_price_mid_axis_and_keeps_every_bar() {
        for (price, expected) in [
            (108.0, (100.0, 116.0)),
            (101.0, (92.0, 110.0)),
            (120.0, (100.0, 140.0)),
            (90.0, (70.0, 110.0)),
        ] {
            let mut v = PriceView::new();
            assert!(v.centre_on(price, AUTO), "{price}");
            assert!(!v.is_auto(), "{price}: a manual frame");
            let (lo, hi) = v.resolve(AUTO);
            assert_eq!((lo, hi), expected, "{price}");
            assert!((f64::midpoint(lo, hi) - price).abs() < 1e-9);
            assert!(lo <= AUTO.0 && hi >= AUTO.1, "{price}: no bar clipped");
        }
    }

    /// Upside down the price still lands mid-height, and stays upside down.
    #[test]
    fn centre_on_keeps_the_orientation() {
        for inverted in [false, true] {
            let mut v = PriceView::new();
            v.set_inverted(inverted);
            v.pan(30.0, AUTO);
            assert!(v.centre_on(104.0, AUTO));
            assert_eq!(v.is_inverted(), inverted);
            let scale = v.scale(AUTO, 0.0, 600.0);
            assert!((scale.y(104.0) - 300.0).abs() < 1e-3, "{inverted}");
        }
    }

    #[test]
    fn centre_on_refuses_what_it_cannot_frame() {
        let mut v = PriceView::new();
        assert!(!v.centre_on(f64::NAN, AUTO));
        assert!(!v.centre_on(105.0, (f64::NAN, 110.0)));
        assert!(!v.centre_on(105.0, (105.0, 105.0)), "no span to hold");
        assert!(!v.centre_on_close(None, AUTO), "no bar, no last price");
        assert!(v.is_auto(), "a refused centre leaves the frame alone");
    }

    /// Each resolved gesture reaches its view operation: a flip span routes a
    /// zoom through the drag flip, its absence through the plain zoom.
    #[test]
    fn apply_scale_executes_each_action() {
        let zoom = |flip_span| ScaleAction::Zoom {
            factor: 2.0,
            auto: AUTO,
            flip_span,
        };
        let pan = ScaleAction::Pan {
            delta: 60.0,
            height: 600.0,
            auto: AUTO,
        };
        let rows = [
            ("reset", ScaleAction::Reset, AUTO, false, true),
            ("plain zoom", zoom(None), (95.0, 115.0), false, false),
            ("drag zoom past the flip", zoom(Some(0.1)), AUTO, true, true),
            ("pan", pan, (101.0, 111.0), false, false),
        ];
        for (name, action, range, inverted, auto) in rows {
            let mut v = PriceView::new();
            if matches!(action, ScaleAction::Reset) {
                v.pan(5.0, AUTO);
            }
            v.apply_scale(action);
            let (lo, hi) = v.resolve(AUTO);
            assert!(
                (lo - range.0).abs() < 1e-9 && (hi - range.1).abs() < 1e-9,
                "{name}: {lo}..{hi}"
            );
            assert_eq!(v.is_inverted(), inverted, "{name}");
            assert_eq!(v.is_auto(), auto, "{name}");
        }
    }

    #[test]
    fn scale_carries_the_orientation() {
        let mut v = PriceView::new();
        v.set_inverted(true);
        let scale = v.scale(AUTO, 0.0, 100.0);
        assert!(scale.is_inverted());
        assert!(
            (scale.y(100.0) - 0.0).abs() < f32::EPSILON,
            "lo maps to the top when inverted"
        );
        assert!((scale.y(110.0) - 100.0).abs() < f32::EPSILON);
    }

    /// The flow pane opens with the gutter drag as a plain zoom; every other
    /// pane, and a view built without a pane, flips.
    #[test]
    fn only_the_flow_pane_opens_without_flip_on_drag() {
        let rows = [
            ("new", PriceView::new(), true),
            ("flow pane", PriceView::for_pane(true), false),
            ("time pane", PriceView::for_pane(false), true),
        ];
        for (name, view, flips) in rows {
            assert_eq!(view.flips_on_drag(), flips, "{name}");
            assert_eq!(
                view.drag_flip_span(Some((0.0, 10.0)), None).is_some(),
                flips,
                "{name}"
            );
            assert!(
                view.is_auto() && !view.is_inverted(),
                "{name}: framing as new"
            );
        }
    }

    /// Off, the gutter hands its drag no flip span: however far it expands,
    /// the chart only squeezes, with no ceiling at the threshold.
    #[test]
    fn without_flip_on_drag_an_expanding_drag_never_flips() {
        let mut v = PriceView::new();
        assert!(v.set_flip_on_drag(false), "the choice moved");
        assert!(!v.set_flip_on_drag(false), "asked again, nothing moves");
        for _ in 0..4 {
            v.apply_scale(ScaleAction::Zoom {
                factor: 1000.0,
                auto: AUTO,
                flip_span: v.drag_flip_span(Some(AUTO), Some(10.0)),
            });
            assert!(!v.is_inverted(), "a plain zoom never flips");
        }
        let (lo, hi) = v.resolve(AUTO);
        assert!(
            hi - lo > 10.0 * FLIP_SPAN_FACTOR * 1000.0,
            "no ceiling at the flip threshold: {lo}..{hi}"
        );
        v.set_inverted(true);
        assert!(v.set_flip_on_drag(true));
        assert!(v.is_inverted(), "switching it back leaves the orientation");
    }

    #[test]
    fn forgetting_the_framing_keeps_the_standing_choices() {
        let mut v = PriceView::for_pane(true);
        v.set_inverted(true);
        v.pan(5.0, AUTO);
        v.forget_framing();
        assert!(v.is_auto(), "the manual range is gone");
        assert!(v.is_inverted(), "orientation stands");
        assert!(!v.flips_on_drag(), "flip on drag stands");
    }
}
