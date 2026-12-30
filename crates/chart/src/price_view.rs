//! Manual price-axis control (vertical pan, zoom and orientation).
//!
//! By default the price axis auto-fits the visible bars, once: at the opening
//! and at each act of the trader's on the time view or the bar rule. A vertical
//! drag (pan) or a gutter drag (zoom) switches it to an explicit `(lo, hi)`
//! range. The market changes neither span: it only slides the range, to keep the
//! last price on screen while the pane follows live. The view also owns which way
//! up the chart is: an expanding drag past [`FLIP_SPAN_FACTOR`] or the axis menu's
//! "Inverted chart" toggle flips it. Whether the drag may flip at all is the
//! pane's "Flip on drag" choice ([`PriceView::flips_on_drag`]).

mod drag;

use crate::constants::{FIT_GROW_SECONDS, FIT_GROWN, FIT_OPENING_BARS};
pub use crate::constants::{FLIP_REARM_FRACTION, FLIP_SPAN_FACTOR, FOLLOW_QUIET_SECONDS};
use crate::geometry::PriceScale;
use crate::price_follow::PriceFollow;
use crate::price_tag::GutterFit;
use quantick_appearance::AxisMetrics;
use quantick_chart_interaction::pane_axis::ScaleAction;
use quantick_chart_interaction::trade_display::TradeDisplay;
use quantick_engine::Bar;
use rust_decimal::prelude::ToPrimitive as _;
use std::hash::{Hash as _, Hasher as _};

pub use drag::{AxisDragStep, AxisHand, arrow_cursor};

/// What a pane's frame tells its price view about the live edge.
#[derive(Debug, Clone, Copy, Default)]
pub struct LiveFrame {
    /// A return to live asked for the last price at mid-height.
    pub centre: bool,
    /// The pane shows live, not a time held in the past.
    pub live: bool,
    /// The trader is working on the pane: a button down, a wheel turning, a
    /// drawing half placed, a menu or a text field open. The axis stands
    /// still under him, and for [`FOLLOW_QUIET_SECONDS`] after.
    pub busy: bool,
    /// Of that, he holds something on the pane, an open menu aside: not even
    /// the fit a new bar rule owes is made.
    pub held: bool,
    /// The host's monotonic clock, in seconds.
    pub now: f64,
    /// The plot's height, in points.
    pub height: f32,
    /// Changes when the trader moves the time view, never when the market does.
    pub view: u64,
    /// The bars the series holds.
    pub bars: usize,
    /// When its oldest bar opened, a forming one included: history that
    /// arrives makes it older.
    pub oldest: Option<i64>,
    /// That bar is on screen, or near it: older ones would show at once.
    pub room: bool,
}

/// The auto-fit as it was last made, and where it slid since.
#[derive(Debug, Clone, Copy)]
struct Fit {
    range: (f64, f64),
    view: u64,
    oldest: Option<i64>,
    room: bool,
    /// Still growing to its bars: the chart opened on few, or history came
    /// to a view held in the past or with room for it.
    growing: bool,
    /// Part way through that growth.
    easing: bool,
    /// The history an owed fit waited for is here: fit it, whole, once his
    /// hand is off the pane.
    due: bool,
}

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
    fit: Option<Fit>,
    /// He chose another bar rule and the pane still has room for its history.
    owed: bool,
    follow: PriceFollow,
    /// The decimals this axis writes the shown symbol's prices in.
    decimals: u32,
    /// How wide the gutter this axis is written in stands.
    gutter: GutterFit,
    /// A press that may still open or close that gutter.
    drag: Option<drag::AxisDrag>,
}

impl Default for PriceView {
    fn default() -> Self {
        Self {
            manual: None,
            inverted: false,
            flip_parked: false,
            flip_on_drag: true,
            trades: TradeDisplay::default(),
            fit: None,
            owed: false,
            follow: PriceFollow::default(),
            decimals: 0,
            gutter: GutterFit::default(),
            drag: None,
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
        self.follow.framed(true);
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
        if framed {
            self.follow.forget();
        }
        framed
    }

    /// The frame's live framing of `newest`'s close, the series' last price:
    /// centred when a return to live asked, else slid just enough to stay on
    /// screen while the pane shows live. `auto` is the fit of the bars on
    /// screen now; an auto view takes it up only when the trader moved the
    /// view. The gutter is then fitted to the prices this left on the axis, for
    /// the next frame. Answers whether the range moved.
    pub fn follow(&mut self, newest: Option<&Bar>, auto: (f64, f64), frame: LiveFrame) -> bool {
        let price = newest.and_then(|bar| bar.close.to_f64());
        let moved = price.is_some_and(|price| self.follow_price(price, auto, frame));
        let (low, high) = self.resolve(auto);
        let prices = [low, high, price.unwrap_or(high)];
        (self.gutter).show(prices, self.decimals, frame.busy);
        moved
    }

    fn follow_price(&mut self, price: f64, auto: (f64, f64), frame: LiveFrame) -> bool {
        let before = self.resolve(auto);
        let dt = self.follow.tick(frame.now, frame.busy);
        if frame.centre && self.centre_on(price, auto) {
            self.follow.acted(frame.now);
            return true;
        }
        if self.manual.is_none() {
            self.hold_fit(auto, price, frame, dt);
        } else {
            self.owed = false;
        }
        if frame.live {
            let shift = (self.follow).step(self.resolve(auto), price, frame.height, dt);
            let range = self.manual.as_mut();
            if let Some((lo, hi)) = range.or(self.fit.as_mut().map(|fit| &mut fit.range))
                && shift != 0.0
            {
                (*lo, *hi) = (*lo + shift, *hi + shift);
            }
        } else {
            // A return to live follows again, whatever was left before it.
            self.follow.forget();
        }
        self.resolve(auto) != before
    }

    /// Keep the fit the trader's last act made; the market never remakes it.
    /// A chart still opening, or history filling a view held in the past or
    /// not full yet, eases it out to the bars that came, never in; where he
    /// chose another bar rule, that history is fitted at once.
    fn hold_fit(&mut self, auto: (f64, f64), price: f64, frame: LiveFrame, dt: f64) {
        let opening = frame.bars < FIT_OPENING_BARS;
        let Some(fit) = self.fit.as_mut().filter(|fit| fit.view == frame.view) else {
            if self.fit.is_some() {
                self.follow.acted(frame.now);
            }
            self.fit = Some(Fit {
                range: auto,
                view: frame.view,
                oldest: frame.oldest,
                room: frame.room,
                growing: opening,
                easing: false,
                due: false,
            });
            self.owed &= frame.room;
            self.follow.left(auto, price);
            return;
        };
        let filled = if frame.live {
            let bars = fit.oldest.zip(frame.oldest);
            fit.room && bars.is_some_and(|(held, came)| came < held)
        } else {
            fit.oldest != frame.oldest
        };
        fit.growing |= filled;
        fit.due |= filled && self.owed;
        (fit.oldest, fit.room) = (frame.oldest, frame.room);
        fit.easing = false;
        self.owed &= frame.room;
        if fit.due && !frame.held {
            (fit.range, fit.growing, fit.due) = (auto, opening, false);
            self.follow.left(auto, price);
            return;
        }
        if !fit.growing || frame.busy || (frame.live && self.follow.is_waiting()) {
            return;
        }
        let target = (fit.range.0.min(auto.0), fit.range.1.max(auto.1));
        let part = 1.0 - (-dt / FIT_GROW_SECONDS).exp();
        let (low, high) = (target.0 - fit.range.0, target.1 - fit.range.1);
        if (high - low) * (1.0 - part) > (target.1 - target.0) * FIT_GROWN {
            fit.range.0 += low * part;
            fit.range.1 += high * part;
            fit.easing = true;
        } else {
            fit.range = target;
            fit.growing = opening;
        }
        self.follow.left(fit.range, price);
    }

    /// Whether a live view keeps the last price on screen: always, unless the
    /// trader's own framing left it off, until the next return to live.
    #[must_use]
    pub fn follows_last_price(&self) -> bool {
        !self.follow.is_away()
    }

    /// Seconds until the view next moves by itself: `0` part way through a
    /// slide, `None` while nothing is due.
    #[must_use]
    pub fn moves_in(&self) -> Option<f64> {
        let easing = self.manual.is_none() && self.fit.is_some_and(|fit| fit.easing);
        let view = self.follow.moves_in().or(easing.then_some(0.0));
        view.into_iter()
            .chain(self.gutter.moves_in())
            .reduce(f64::min)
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

    /// Write this axis's prices in the shown symbol's `decimals`.
    pub fn set_decimals(&mut self, decimals: u32) {
        self.decimals = decimals;
    }

    /// Name the symbol this axis shows: only another one refits its gutter.
    pub fn set_market(&mut self, symbol: &str) {
        let mut market = std::hash::DefaultHasher::new();
        symbol.hash(&mut market);
        self.gutter.on_market(market.finish());
    }

    /// Hold the gutter wide enough for tags `glyphs` long: an order's level may
    /// have more digits than the prices on the axis.
    pub fn hold_tags(&mut self, glyphs: usize) {
        self.gutter.hold_tags(glyphs);
    }

    /// `metrics` with this axis's own gutter in it: as wide as the longest
    /// price it has had to show, as the theme fixes it, or closed. `over_panes` says
    /// indicator panes write their values in the same column.
    #[must_use]
    pub fn axis_metrics(&self, metrics: AxisMetrics, over_panes: bool) -> AxisMetrics {
        let gutter = self.gutter.width(&metrics, over_panes);
        AxisMetrics { gutter, ..metrics }
    }

    /// Whether this axis's gutter is open, at its fitted width, or closed to a
    /// strip with its tags inside the plot.
    #[must_use]
    pub fn is_axis_open(&self) -> bool {
        self.gutter.is_open()
    }

    /// Open or close this axis's gutter: the one door for the axis menu's
    /// "Price axis" row, the calls, the strip's double click and the divider's
    /// drag ([`Self::drag_axis`]). Answers whether it moved.
    pub fn set_axis_open(&mut self, open: bool) -> bool {
        self.gutter.set_open(open)
    }

    /// Measure in `metrics` the width this axis's tags take inside the plot
    /// while its gutter is closed.
    pub fn measure_inside_tags(&mut self, metrics: &AxisMetrics) {
        self.gutter.measure_inside(metrics);
    }

    /// Cut a gutter that has shown no price yet for `newest`, the pane's last bar,
    /// before the frame is laid out; one that has keeps its width.
    pub fn open_gutter(&mut self, newest: Option<&Bar>) {
        if let Some(price) = newest.and_then(|bar| bar.close.to_f64()) {
            self.gutter.open(price, self.decimals);
        }
    }

    /// Take the width this axis's gutter is drawn at, for the tags in it.
    pub fn set_gutter_width(&mut self, width: f32) {
        self.gutter.draw_at(width);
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

    /// The `(lo, hi)` range to display: the manual range if set, else the
    /// auto-fit held since the trader last moved the view, else `auto`.
    #[must_use]
    pub fn resolve(&self, auto: (f64, f64)) -> (f64, f64) {
        (self.manual.or(self.fit.map(|fit| fit.range))).unwrap_or(auto)
    }

    /// The frame's price→pixel mapping in one call: the resolved range over
    /// `[top, bottom]`, carrying this view's orientation and decimals — so no
    /// caller can rebuild the scale and forget either.
    #[must_use]
    pub fn scale(&self, auto: (f64, f64), top: f32, bottom: f32) -> PriceScale {
        let (lo, hi) = self.resolve(auto);
        PriceScale::from_range(lo, hi, top, bottom)
            .with_inverted(self.inverted)
            .with_decimals(self.decimals)
            .with_tag_room(self.gutter.tag_room())
    }

    /// Return to auto-fitting the visible bars. Framing only: orientation is a
    /// standing choice with doors of its own, and a reset that also turned the
    /// chart over would make the panic gesture mean two things at once.
    pub fn reset(&mut self) {
        self.manual = None;
        self.fit = None;
        self.follow.forget();
    }

    /// Fit the bars of a rule the trader just chose, now and whole again when
    /// their history comes: until the pane is full or he frames it himself.
    pub fn fit_new_rule(&mut self) {
        self.reset();
        self.owed = true;
    }

    /// Forget everything measured against the bars on screen (the manual
    /// range and a parked flip) for a series that starts over. Orientation
    /// and "Flip on drag" are the trader's standing choices about the view,
    /// not about these bars, so they stay.
    pub fn forget_framing(&mut self) {
        self.reset();
        self.owed = false;
        self.flip_parked = false;
        self.gutter.rebuild();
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
        self.follow.framed(true);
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

    /// The canvas drag's vertical part: [`Self::pan_pixels`], a price framing
    /// only when the drag set off up or down (`price`). A time pan's wobble
    /// moves the frame but never stops it following the last price.
    pub fn pan_drag(&mut self, delta_px: f64, height: f64, auto: (f64, f64), price: bool) {
        let before = self.follow;
        self.pan_pixels(delta_px, height, auto);
        if !price && self.follow != before {
            self.follow = before;
            self.follow.framed(false);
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
        // A span, not a place: it never sends a followed price off screen.
        self.follow.framed(self.follow.is_away());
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
