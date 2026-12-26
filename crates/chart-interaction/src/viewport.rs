//! The scrollable/zoomable viewport over the bar series (TradingView-style).
//!
//! Bars have a **fixed pixel width** (the zoom); the newest bar sits near the
//! right edge, and the view is a window that can pan freely — through history and
//! into empty space past the newest bar — so dragging always moves the chart,
//! even when there are only a handful of bars. This is the pure state behind
//! that (pixels per bar + the fractional bar index at the right edge + a follow
//! flag), unit-tested in CI with no egui or input handling.
//!
//! One thing it owns that a plain window would not: **room to project into.**
//! How far past the newest bar the view may go is derived from the window
//! ([`Viewport::projection_margin_bars`]), so pushing the chart left always
//! clears about a screen of empty canvas — enough for a channel or a
//! Fibonacci extension drawn out in front of the market.
//!
//! One law it enforces by construction: **one bar, one candle, at every
//! zoom.** A trader who entered on a single bar of their rule — the elephant
//! bar an imbalance rule cut — must be able to trust that every candle on
//! screen *is* one bar of that rule. There is no level of detail here, no
//! aggregation, nothing that changes what a candle means when the zoom moves.
//!
//! It owns the candles' pane only. The live lane is a band of screen beside it
//! with a clock of its own, so nothing here reaches the tape.

/// Narrowest a bar can be drawn, in pixels — the zoom-out floor.
///
/// One pixel is the honest floor: each bar still owns its own pixel column,
/// so every mark on screen is attributable to exactly one bar of the
/// configured rule. Below it neighbouring bars would share pixels and the
/// chart would stop being a drawing of the bars — squeezing may make bars
/// thin, never make them lie. (The old floor was 2 px; this doubles the
/// history a window holds, with nothing merged to pay for it.)
pub const MIN_PX_PER_BAR: f32 = 1.0;
/// Pixels per bar a chart opens on, and an order-flow pane from a saved
/// workspace, which keeps no zoom of its own.
pub const DEFAULT_PX_PER_BAR: f32 = 8.0;
/// Pixels per bar a new order-flow pane opens on: the trades loaded at the
/// opening fill a maximised pane, and one screen shows the recent swings.
pub const FLOW_OPENING_PX_PER_BAR: f32 = 16.0 / 3.0;
/// Widest a candle slot can be, in pixels (max zoom-in).
///
/// Sized for the footprint's widest style at the latest the trader can ask
/// detail to arrive. The ceiling has moved twice for the same reason: 64 px
/// kept the `sell × buy` ladder permanently out of reach, and 160 did the same
/// to the three-column cluster once `detail_scale` was turned up — the style
/// existed, the registry offered it, and no zoom could draw it.
///
/// The number is that promise, stated: the widest floor any style declares,
/// multiplied by the top of the detail-scale range, rounded up. It is guarded
/// by `every_style_is_reachable_at_some_zoom_and_every_detail_scale`, so a
/// style added with a wider floor fails loudly here rather than becoming an
/// entry nothing can select into view. At this width a 1900 px pane holds
/// seven bars — the "read these few candles" zoom the cluster is for.
pub const MAX_CANDLE_WIDTH: f32 = 256.0;
/// How much wider the candles get when a triple click on the canvas adds a
/// zoom to the double click's return to live; [`MAX_CANDLE_WIDTH`] still caps it.
pub const TRIPLE_CLICK_ZOOM: f32 = 2.0;
/// Most of the window the projection margin may take, as a fraction.
///
/// Four fifths, so a fifth of the screen always still holds candles. Leaving
/// only the newest bar was the obvious reading of "push it all the way left",
/// and it makes the view useless for the thing it exists for: the price axis
/// auto-fits what is visible, so a window holding one bar collapses to that
/// bar's range, and a channel projected into the empty space is drawn against
/// a scale that says nothing about the move it came from. A fifth of a screen
/// of candles keeps the scale meaningful and still clears four fifths to draw
/// into — more room than the old fixed margin gave at any zoom.
const MAX_PROJECTION_FRACTION: f32 = 0.8;
/// Smallest projection margin, in bar slots, when there is no usable window
/// width to derive one from (mid-layout, or a pane a few pixels wide). Small
/// enough to mean nothing on a real chart, large enough that the gesture is
/// never dead.
const MIN_PROJECTION_BARS: f32 = 8.0;

/// How many bars the live overview fits across the candles' width — the
/// zoom a double click on empty canvas returns to: the recent move and its
/// context on one screen, never a close-up of the last few candles.
pub const OVERVIEW_BARS: usize = 160;
/// Narrowest spacing the live overview fits a narrow pane at, in pixels per
/// bar: below it a candle stops reading as a body and a wick.
pub const OVERVIEW_MIN_PX_PER_BAR: f32 = 3.0;
/// How far from a candle's wick span and slot a double click still lands on
/// that candle, in pixels. Forgiving, because a one-pixel wick or a doji at a
/// narrow zoom can only be hit by luck without it.
pub const CANDLE_PICK_TOLERANCE_PX: f32 = 4.0;

/// Time constant of the live edge's way back once the trader lets go, and how
/// near the newest bar it arrives.
const LIVE_EDGE_EASE_SECONDS: f32 = 0.2;
const LIVE_EDGE_BACK_PX: f32 = 0.5;

/// The visible window over a bar series.
#[derive(Debug, Clone, Copy)]
pub struct Viewport {
    /// Pixels per **bar** — the zoom.
    px_per_bar: f32,
    /// `Some(index)` when the trader has taken the right edge somewhere;
    /// `None` pins it to the newest bar and lets new bars carry it along.
    ///
    /// A latch, not a threshold — the same shape the vertical price view
    /// uses for the vertical axis, and for the same reason. Any real drag takes
    /// it, so there is no distance below which a gesture is discarded: with
    /// `follow` re-derived from "is the edge near enough to the newest bar"
    /// instead, every per-frame delta smaller than that distance was thrown
    /// away on the next read, and a slow drag moved nothing at all. Whichever
    /// unit that distance was written in, some zoom made it wide enough to eat
    /// a whole gesture.
    ///
    /// The value may exceed `total - 1`: past the newest bar is empty canvas
    /// to project into, and a deliberate place to be.
    right_bar: Option<f32>,
    /// The spacing the pane opened on — the default, or a launch hook's —
    /// and the one [`Self::reset_zoom`] returns to.
    opening_px_per_bar: f32,
    /// Bars the live edge stands behind the newest one: those that opened
    /// while the trader's hand held the chart ([`Self::hold_live_edge`]).
    behind: f32,
    /// Counts the times the trader moved the right edge; history that shifts
    /// it does not count.
    edge_moves: u32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            px_per_bar: DEFAULT_PX_PER_BAR,
            right_bar: None,
            opening_px_per_bar: DEFAULT_PX_PER_BAR,
            behind: 0.0,
            edge_moves: 0,
        }
    }
}

impl Viewport {
    /// A viewport following the live edge at the default zoom.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pixels per bar — how far apart two neighbouring bars sit. This is the
    /// zoom, and the number every pixel↔bar conversion uses.
    #[must_use]
    pub fn px_per_bar(&self) -> f32 {
        self.px_per_bar
    }

    /// Width of one drawn candle slot, in pixels — always one bar's width.
    ///
    /// One bar, one candle, is a law of this chart, not a level of detail:
    /// a candle that could stand for several bars would make every candle
    /// untrustworthy at some zoom, and a trader enters on *one* bar.
    #[must_use]
    pub fn candle_width(&self) -> f32 {
        self.px_per_bar
    }

    /// Whether the right edge is pinned to the newest bar.
    #[must_use]
    pub fn follows_live(&self) -> bool {
        self.right_bar.is_none()
    }

    /// Whether the newest bar is in the window: following live, or pushed past
    /// it into empty canvas. `false` once the view is held in the past.
    #[must_use]
    pub fn shows_newest(&self, total: usize) -> bool {
        (self.right_bar).is_none_or(|edge| edge >= total.saturating_sub(1) as f32)
    }

    /// The live edge under the trader's hand: `opened` bars since the last
    /// call stay out of the window while he is `held` to what is drawn, so
    /// nothing moves under him; let go, the edge eases back to the newest bar
    /// over `dt` seconds. Answers whether it is still on its way.
    pub fn hold_live_edge(&mut self, opened: usize, held: bool, dt: f32) -> bool {
        if self.right_bar.is_some() {
            self.behind = 0.0;
        } else if held {
            self.behind += opened as f32;
        } else if self.behind > 0.0 {
            self.behind *= (-dt / LIVE_EDGE_EASE_SECONDS).exp();
            if self.behind * self.px_per_bar < LIVE_EDGE_BACK_PX {
                self.behind = 0.0;
            }
        }
        !held && self.behind > 0.0
    }

    /// One number that changes when the trader moves the view and stays put
    /// while bars come at either end: the zoom and the moves of the edge.
    #[must_use]
    pub fn gesture_fingerprint(&self) -> u64 {
        (u64::from(self.px_per_bar.to_bits()) << 32) | u64::from(self.edge_moves)
    }

    /// The trader's own move of the right edge.
    fn take_edge(&mut self, right_bar: Option<f32>) {
        if self.right_bar != right_bar {
            self.right_bar = right_bar;
            self.edge_moves = self.edge_moves.wrapping_add(1);
        }
    }

    /// Zoom by a multiplicative factor: `> 1` widens the candles (zoom in),
    /// `< 1` narrows them (zoom out). Anchored to the right edge — the newest
    /// bar stays put.
    pub fn zoom(&mut self, factor: f32) {
        if factor > 0.0 && factor.is_finite() {
            self.px_per_bar = (self.px_per_bar * factor).clamp(MIN_PX_PER_BAR, MAX_CANDLE_WIDTH);
        }
    }

    /// Set the zoom directly to `px` per bar, clamped to the same bounds the
    /// gesture obeys. This is the scripted entry (`QUANTICK_CANDLE_WIDTH`) to
    /// the zoom the scroll gesture reaches — one clamp, two doors.
    pub fn set_px_per_bar(&mut self, px: f32) {
        if px.is_finite() && px > 0.0 {
            self.px_per_bar = px.clamp(MIN_PX_PER_BAR, MAX_CANDLE_WIDTH);
        }
    }

    /// Open on `px` per bar: the zoom now, and the one a reset returns to.
    /// The scripted opening (`QUANTICK_CANDLE_WIDTH`), clamped as the gesture is.
    pub fn open_at_px_per_bar(&mut self, px: f32) {
        self.set_px_per_bar(px);
        self.opening_px_per_bar = self.px_per_bar;
    }

    /// The view of a new series: live, at the spacing the pane opened on.
    pub fn reopen(&mut self) {
        let opening = self.opening_px_per_bar;
        *self = Self::new();
        self.open_at_px_per_bar(opening);
    }

    /// Back to the spacing the pane opened on; the right edge stays put.
    pub fn reset_zoom(&mut self) {
        self.px_per_bar = self.opening_px_per_bar;
    }

    /// The bar index at the right edge for a series of `total` bars.
    #[must_use]
    pub fn right_edge_bar(&self, total: usize) -> f32 {
        self.right_bar
            .unwrap_or_else(|| (total.saturating_sub(1) as f32 - self.behind).max(0.0))
    }

    /// Pan by `dx` pixels (a drag delta). Positive `dx` (drag right) reveals
    /// older bars — the right edge moves into the past; negative moves toward
    /// the present. Coming back *to* the newest bar resumes following.
    ///
    /// The past end stops at the oldest bar loaded; the future end is left
    /// open here and bounded once per frame by [`Self::clamp_to_window`],
    /// which is the only place that knows how wide the window is.
    ///
    /// **Every non-zero drag counts.** A drag does not arrive as one delta —
    /// it arrives as a stream of per-frame deltas of a few pixels each — so a
    /// rule that discards deltas under some distance discards the whole
    /// gesture, and any distance is too wide at some zoom. That is why the
    /// edge is a latch rather than a boolean re-derived from how near the
    /// newest bar it landed.
    pub fn pan_pixels(&mut self, dx: f32, total: usize) {
        if total == 0 || self.px_per_bar <= 0.0 || dx == 0.0 || !dx.is_finite() {
            return;
        }
        let newest = (total - 1) as f32;
        let current = self.right_edge_bar(total);
        let next = (current - dx / self.px_per_bar).max(0.0);
        // Walking back to the live edge from the past hands control back;
        // pushing *past* it is the projection gesture, and keeps its margin.
        self.take_edge((dx >= 0.0 || current >= newest || next < newest).then_some(next));
    }

    /// How far past the newest bar the right edge may sit, in bar slots, for a
    /// candle area `window_px` wide.
    ///
    /// The margin *is* the window, less the bars that stay on screen: pushed
    /// all the way left, the newest bar sits at the left edge and the rest of
    /// the window is empty canvas — a full screen to project a channel or a
    /// Fibonacci extension into, which is what the gesture is for.
    ///
    /// A fixed slot count cannot do that job, and the old one (40 slots) is
    /// why the margin read as short: it is two thirds of a screen at 2 px per
    /// candle and a fifth of one at 8 px, so the same drag bought a different
    /// amount of room at every zoom, and least of all where a trader is most
    /// likely to be projecting.
    #[must_use]
    pub fn projection_margin_bars(&self, window_px: f32) -> f32 {
        if !window_px.is_finite() || window_px <= 0.0 || self.px_per_bar <= 0.0 {
            return MIN_PROJECTION_BARS;
        }
        (window_px * MAX_PROJECTION_FRACTION / self.px_per_bar).max(MIN_PROJECTION_BARS)
    }

    /// Hold the view inside what a `window_px`-wide candle area may show.
    ///
    /// Called once per frame after the gestures, because two of them leave the
    /// view outside its bounds by construction: [`Self::pan_pixels`] lets the
    /// future end run free, and [`Self::zoom`] does not know the window at all
    /// — zooming in while pushed fully left would otherwise multiply the empty
    /// space and walk the candles off the screen.
    pub fn clamp_to_window(&mut self, window_px: f32, total: usize) {
        let (Some(right_bar), true) = (self.right_bar, total > 0) else {
            return;
        };
        let newest = (total - 1) as f32;
        let max_right = newest + self.projection_margin_bars(window_px);
        // Clamping never hands control back: a view pushed into the margin and
        // then squeezed by a narrower window is still a view the trader placed.
        self.right_bar = Some(right_bar.clamp(0.0, max_right));
    }

    /// Pin the right edge back to the newest bar.
    pub fn snap_to_live(&mut self) {
        self.take_edge(None);
        self.behind = 0.0;
    }

    /// The spacing the live overview leaves this view at, for a candle area
    /// `history_px` wide: about [`OVERVIEW_BARS`] bars across, no narrower
    /// than [`OVERVIEW_MIN_PX_PER_BAR`] and no wider than the opening
    /// [`DEFAULT_PX_PER_BAR`]. It only ever narrows the candles — a view
    /// already zoomed out keeps its width. Without a usable width it is the
    /// spacing now.
    #[must_use]
    pub fn overview_px_per_bar(&self, history_px: f32) -> f32 {
        if !(history_px.is_finite() && history_px > 0.0) {
            return self.px_per_bar;
        }
        let target =
            (history_px / OVERVIEW_BARS as f32).clamp(OVERVIEW_MIN_PX_PER_BAR, DEFAULT_PX_PER_BAR);
        self.px_per_bar.min(target)
    }

    /// Back to the live edge at [`Self::overview_px_per_bar`]; a second call
    /// changes nothing.
    pub fn snap_to_live_overview(&mut self, history_px: f32) {
        self.set_px_per_bar(self.overview_px_per_bar(history_px));
        self.snap_to_live();
    }

    /// Whether `pointer` is on a candle: within [`CANDLE_PICK_TOLERANCE_PX`]
    /// of the wick span `wick_y(slot)` returns for a slot whose centre is
    /// within half a slot (or the tolerance, at a narrower zoom) of the
    /// pointer. `wick_y` answers the screen y of a slot's high and low in
    /// either order, or `None` where no bar is drawn.
    ///
    /// Cost: a double click only, over at most the slots inside that reach.
    pub fn on_candle(
        &self,
        pointer: [f32; 2],
        chart_right: f32,
        total: usize,
        wick_y: impl Fn(usize) -> Option<(f32, f32)>,
    ) -> bool {
        let [x, y] = pointer;
        if total == 0 || self.px_per_bar <= 0.0 || !x.is_finite() || !y.is_finite() {
            return false;
        }
        let reach = (0.5 * self.candle_width()).max(CANDLE_PICK_TOLERANCE_PX);
        let first = self.bar_at_x(x - reach, chart_right, total).ceil().max(0.0);
        let last = self
            .bar_at_x(x + reach, chart_right, total)
            .floor()
            .min((total - 1) as f32);
        if first > last {
            return false;
        }
        (first as usize..=last as usize).any(|slot| {
            wick_y(slot).is_some_and(|(a, b)| {
                (a.min(b) - CANDLE_PICK_TOLERANCE_PX..=a.max(b) + CANDLE_PICK_TOLERANCE_PX)
                    .contains(&y)
            })
        })
    }

    /// Bring `bar` to the middle of a window `width_px` wide — the object
    /// manager's "select and centre". Clamped to the newest bar (no future
    /// margin: nothing to centre on out there), so centring an object near
    /// the live edge lands on it and resumes following.
    pub fn center_on_bar(&mut self, bar: f32, width_px: f32, total: usize) {
        if total == 0 || self.px_per_bar <= 0.0 {
            return;
        }
        let newest = (total - 1) as f32;
        let half_window = 0.5 * width_px / self.px_per_bar;
        let placed = (bar + half_window).clamp(0.0, newest);
        // Centring on something at or past the live edge pins the edge to the
        // newest bar, and that *is* following — anything short of it is a
        // place the trader asked to look at, whatever the zoom makes of the
        // remaining distance.
        self.take_edge((placed < newest).then_some(placed));
    }

    /// Account for bars appearing at — or leaving — the front of the series:
    /// shift the right-edge bar index by the same amount so the visible window
    /// keeps showing the same bars instead of jumping.
    ///
    /// Signed, because the front can shrink as well as grow. Prepending older
    /// trades adds bars; re-trimming a venue prefix against a series that has
    /// just been re-cut further back *removes* them, and a window that only
    /// knew how to move one way would jump on the other.
    ///
    /// A no-op while following live — the newest bar, and thus the right edge,
    /// is unchanged whatever happened in front of it.
    pub fn shift_right_edge(&mut self, delta: isize) {
        let (Some(right_bar), true) = (self.right_bar, delta != 0) else {
            return;
        };
        self.right_bar = Some((right_bar + delta as f32).max(0.0));
    }

    /// Put the right edge back on `bar` of a series that was rebuilt under it.
    ///
    /// A rebuild (a new bar type or threshold) re-aligns every index: bar 2000
    /// of a tick series and bar 2000 of a volume series are not the same
    /// market moment, and the new series may not even be that long — a stale
    /// index leaves the window past the end of the data, showing nothing. The
    /// caller re-derives which bar the edge belongs on (by time, the one thing
    /// a rebuild preserves) and hands it over here; `None` means there is
    /// nothing left to anchor to, so the view returns to the live edge.
    ///
    /// A view already following live is left alone: its right edge is the
    /// newest bar by definition, whatever the rebuild did.
    ///
    /// The sibling of [`Self::shift_right_edge`], for the case that one cannot
    /// serve: prepending older history moves every index by a known count, so
    /// that one shifts by it; a re-cut series — a path-dependent rule's after
    /// a prepend, too — has no such count, so this one takes the destination
    /// outright.
    pub fn reanchor(&mut self, bar: Option<usize>, total: usize) {
        if self.right_bar.is_none() {
            return;
        }
        match bar {
            Some(index) if total > 0 => {
                let newest = (total - 1) as f32;
                let anchored = (index as f32).clamp(0.0, newest);
                // The anchor is an exact bar index, so "is it the newest one"
                // is an exact question. Answering it with a distance made a
                // one-bar-old anchor read as live at low zoom, and the view
                // scrolled away from where the trader had parked it.
                self.right_bar = (anchored < newest).then_some(anchored);
            }
            _ => self.snap_to_live(),
        }
    }

    /// A history publication keeps the current fractional pan or future
    /// projection beside its newly resolved reference bar. Unlike a deliberate
    /// series switch, publication never reacquires the live-follow latch.
    pub fn reanchor_history(&mut self, bar: Option<usize>, offset: f32) {
        if self.right_bar.is_some()
            && let Some(bar) = bar
        {
            self.right_bar = Some((bar as f32 + offset).max(0.0));
        }
    }

    /// The x-pixel centre of bar `index`, given the chart's right edge x and the
    /// series length. The newest bar sits half a candle in from `chart_right`.
    #[must_use]
    pub fn x_center(&self, index: usize, chart_right: f32, total: usize) -> f32 {
        self.x_at_bar_position(index as f32, chart_right, total)
    }

    /// Map a fractional bar-centre coordinate to x pixels.
    ///
    /// Integer positions are bar centres, and half a slot of clearance keeps
    /// the bar at the right edge fully on screen. Order-book timestamps use
    /// fractional positions so several depth updates can be shown inside one
    /// activity-sampled bar without changing candle spacing.
    #[must_use]
    pub fn x_at_bar_position(&self, bar_position: f32, chart_right: f32, total: usize) -> f32 {
        let right_bar = self.right_edge_bar(total);
        chart_right - (right_bar - bar_position) * self.px_per_bar - 0.5 * self.candle_width()
    }

    /// The fractional bar index under `x` pixels — the inverse of
    /// [`Self::x_at_bar_position`], and the only one.
    ///
    /// Placing a drawing and drawing it are the same projection read in
    /// opposite directions; written out twice they would disagree the first
    /// time the projection changed, and a drift here puts an anchor on the
    /// wrong bar.
    #[must_use]
    pub fn bar_at_x(&self, x: f32, chart_right: f32, total: usize) -> f32 {
        if self.px_per_bar <= 0.0 {
            return self.right_edge_bar(total);
        }
        self.right_edge_bar(total) - (chart_right - x - 0.5 * self.candle_width()) / self.px_per_bar
    }

    /// The bar slot a fractional bar coordinate names: the half-open interval
    /// `(i - 0.5, i + 0.5]` belongs to bar `i`.
    ///
    /// Two producers write these coordinates and they do not use the same
    /// convention, which is why the rule is stated as an interval rather than
    /// as "round" or "truncate":
    ///
    /// * [`Self::bar_at_x`] answers in bar *centres* — bar `i` reads exactly
    ///   `i` at its centre and `i - 0.5` at its left edge. Truncating that
    ///   names the bar to the *left* for the whole left half of every candle,
    ///   which is half the pixels of every candle on the chart.
    /// * `PaneSeriesRead::slot_of_time` writes a time-derived anchor at the slot's
    ///   far *edge*, `i + 0.5`, deliberately. Rounding that to nearest sends
    ///   it to `i + 1` — every re-anchored drawing a bar late, silently.
    ///
    /// Closing the interval at the top is what serves both: `i` reads `i`, and
    /// so does `i + 0.5`. Written as `(bar - 0.5).ceil()` because that is the
    /// arithmetic that says it, and `round` is the one that does not.
    ///
    /// `None` for a coordinate that is not a slot at all: not finite, or left
    /// of the first bar. Unbounded on the right, because the empty space past
    /// the newest bar is a real place a trader draws in — the caller decides
    /// what a slot out there means (see `ChartPane::anchor_time`).
    #[must_use]
    pub fn slot_of(bar: f32) -> Option<usize> {
        crate::annotation::slot_at_position(bar)
    }

    /// The bar under `x` pixels, bounded by a series of `total` bars.
    ///
    /// The one question "which candle am I pointing at?" — asked by the axis
    /// compass, by the control plane's cursor scope and by every hit test that
    /// needs a whole bar rather than a fraction of one.
    #[must_use]
    pub fn slot_at_x(&self, x: f32, chart_right: f32, total: usize) -> Option<usize> {
        Self::slot_of(self.bar_at_x(x, chart_right, total)).filter(|slot| *slot < total)
    }

    /// The `[start, end)` bar indices at least partly visible in a chart `width`
    /// pixels wide over `total` bars. Generous by up to a bar at each edge (the
    /// caller clips), so nothing pops in late.
    #[must_use]
    pub fn visible_range(&self, width: f32, total: usize) -> (usize, usize) {
        if total == 0 || self.px_per_bar <= 0.0 {
            return (0, 0);
        }
        let right_bar = self.right_edge_bar(total);
        let bars_across = width / self.px_per_bar;
        let start = (right_bar - bars_across).floor().max(0.0) as usize;
        let end = (right_bar.floor() as i64 + 2).clamp(0, total as i64) as usize;
        let start = start.min(end);
        (start, end)
    }
}

#[cfg(test)]
#[path = "viewport_tests.rs"]
mod viewport_tests;
