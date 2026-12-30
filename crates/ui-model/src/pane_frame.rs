//! What the last draw measured — the geometry the passes outside it ask for.
//!
//! A pane's input pass runs *before* its draw pass, and several things that are
//! neither pass at all need a point on this pane: the scripted right-clicks of
//! `QUANTICK_CONTEXT_MENU`, the inspector's placement, the tab's shared-drawing
//! projection. All of them want the rect the draw actually used, and computing
//! it a second time is how two answers start to disagree.
//!
//! So the draw publishes what it measured here and everything else reads it.
//! Grouped rather than spread across the window's `ChartPane` because they share
//! one lifetime — written by one pass, read until the next — and one meaning:
//! every field is *where something was last frame*, never what it should be.
//! The `last_` prefix each of them used to carry is this struct's name now.

use quantick_chart::axis_scene::LastPrice;
use quantick_chart::covered_prices::CoveredPrices;
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PixelRect;
use quantick_chart::price_tag::RowChip;
use quantick_drawings::gesture::{Band, Bands};

use crate::layout_button::Foot;

/// The geometry the last draw published. See the module docs.
///
/// Not `Debug` or `Clone`, for the same reason the window's `ChartPane` is
/// neither: a pane is a place, not a value, and the bands it last painted
/// hold no cheaper copy than the draw that produced them.
pub struct PaneFrame {
    pub axis_metrics: quantick_appearance::AxisMetrics,
    /// The candles last painted and the prices they hide beside a closed axis.
    pub covered: CoveredPrices,
    /// The lane's divider last frame, and the handle that resizes it: `None` means
    /// no lane. The input pass runs before the draw computes it.
    pub lane_divider_x: Option<f32>,
    /// Where the candles ended last frame: the divider, or a closed tape's rail.
    pub candles_right: Option<f32>,
    /// Each side's own rectangle, as the last layout split the chart.
    pub sides: quantick_chart::pane_split::PaneSides,
    /// Actual indicator legend footprint, published before floating chrome.
    pub indicator_legend: Option<PixelRect>,
    /// The canvas the last draw used. Published for the same reason the divider
    /// is: something outside the draw needs a point on this pane — the scripted
    /// right-click of `QUANTICK_CONTEXT_MENU` — and computing the geometry a
    /// second time is how two answers start to disagree.
    pub chart_rect: Option<PixelRect>,
    /// The whole rect this pane was last painted into, gutters and time strip
    /// included — and set whether or not the pane had anything to draw, which
    /// is what separates it from [`Self::chart_rect`]. The feed's one-line
    /// offline note is placed against it: an explanation belongs on the pane
    /// with nothing in it, which is precisely the pane that has room for one.
    pub area: Option<PixelRect>,
    /// A flow pane's row of side headers as [`quantick_chart::pane_bands::split_flow_pane`] carved it.
    pub side_row: Option<PixelRect>,
    /// Whether the last draw stood on the canvas: a floating chart has no
    /// layout strip, nor has one that is not drawn.
    pub docked: bool,
    /// The capsules painted last frame, one per chart side: a press on one never
    /// moves focus, and the status badge stands below the one at the right end.
    pub capsules: [Option<PixelRect>; 2],
    /// The price gutter of the last draw, published for the same reason: the
    /// scripted right-click of `QUANTICK_CONTEXT_MENU=axis` needs a point that
    /// is really on the axis, not a guess about where the gutter probably is.
    pub price_gutter: Option<PixelRect>,
    /// The candles' segment of the bottom time strip, published for the same
    /// reason again: `QUANTICK_CONTEXT_MENU=time` needs a point that is really
    /// on the time axis, and past the lane divider the strip belongs to the
    /// tape's own window rather than to this menu.
    pub time_strip: Option<PixelRect>,
    /// The tape's segment of the time strip, past the lane divider: where
    /// the tape's time axis lives, and so whether the pane has one.
    pub lane_time_strip: Option<PixelRect>,
    /// The newest close as this frame shows it; `None` with its layer off.
    pub last_price: Option<LastPrice>,
    /// How much of the time row the layout button takes at its left end, set as it is drawn.
    pub button_px: f32,
    /// The automatic tape window at the last draw — the recent bars' typical
    /// duration. Only the menu reads it, and only to state what "follows the
    /// bars" currently amounts to; the drawing itself is handed the resolved
    /// window, never this.
    pub lane_reference_ms: Option<i64>,
    /// Last frame's auto-fit price range, for pixel↔price maths in the input
    /// handler (which runs before the draw computes it).
    pub auto_range: Option<(f64, f64)>,
    /// Last frame's flip reference: the span the price gutter's expanding
    /// drag counts [`FLIP_SPAN_FACTOR`](quantick_chart::price_view::FLIP_SPAN_FACTOR)
    /// of before the chart turns over — the visible bars' fit, never
    /// narrower than [`Self::auto_range`]'s.
    pub flip_span: Option<f64>,
    /// Last frame's chart height. See [`Self::auto_range`].
    pub chart_height: f32,
    /// Last frame's chart top. See [`Self::auto_range`].
    pub chart_top: f32,
    /// The chart pane from the last frame (excludes axes and the live lane),
    /// for inspector placement and manager centring.
    pub chart_area: Option<PixelRect>,
    /// The bands the last draw painted, kept for the passes that run outside it:
    /// the tab's shared-drawing projection and the inspector's "which band is
    /// this on". Reused every frame rather than rebuilt, so the draw pass
    /// allocates no container.
    pub bands: Bands,
    /// The raw canvas area the last frame split into chart, panes and gutters.
    /// Kept so a caller that needs a band it does not otherwise see — the pane
    /// axis tests aiming a drag at a pane's own gutter — asks `plot_split` for
    /// it rather than re-deriving the layout and drifting from it.
    pub plot_area: Option<PixelRect>,
    /// Where the last draw put the picked trade's marks: a click on one keeps the pick.
    pub picked_trade: Option<[[f32; 2]; 2]>,
}

impl PaneFrame {
    /// What the layout button and the last price leave of a `strip` of the time row to its
    /// other marks.
    #[must_use]
    pub fn time_text(&self, strip: FlowRect) -> FlowRect {
        RowChip::beside(self.price_chip(), self.past_button(strip))
    }

    fn price_chip(&self) -> Option<&RowChip> {
        self.last_price.as_ref()?.chip.as_ref()
    }

    /// `strip`, a part of the time row, from where the layout button ends.
    #[must_use]
    pub fn past_button(&self, strip: FlowRect) -> FlowRect {
        let free = (self.area).map_or(strip.left, |area| area.left + self.button_px);
        FlowRect {
            left: free.clamp(strip.left, strip.right.max(strip.left)),
            ..strip
        }
    }

    /// What the layout button is placed by, once the pane was drawn.
    #[must_use]
    pub fn foot(&self) -> Option<Foot> {
        let (time, pane) = (self.time_strip?, self.area?);
        let row = FlowRect {
            left: time.left,
            top: time.top,
            right: time.right,
            bottom: time.bottom,
        };
        Some(Foot {
            pane,
            time,
            free_to: RowChip::beside(self.price_chip(), row).right,
        })
    }
}

impl Default for PaneFrame {
    /// Nothing measured yet. The two lengths are not zero: a pane is asked for
    /// pixel↔price maths on the very first input pass, before any draw has
    /// published a height, and a zero height there is a division by zero.
    fn default() -> Self {
        Self {
            axis_metrics: Default::default(),
            covered: Default::default(),
            lane_divider_x: None,
            candles_right: None,
            sides: Default::default(),
            indicator_legend: None,
            chart_rect: None,
            area: None,
            side_row: None,
            docked: false,
            capsules: [None; 2],
            price_gutter: None,
            time_strip: None,
            lane_time_strip: None,
            last_price: None,
            button_px: 0.0,
            lane_reference_ms: None,
            auto_range: None,
            flip_span: None,
            chart_height: 1.0,
            chart_top: 0.0,
            chart_area: None,
            bands: Bands::new(),
            plot_area: None,
            picked_trade: None,
        }
    }
}

impl PaneFrame {
    /// Discard a pane's last draw when the canvas leaves only its rail visible.
    pub fn clear_hidden(&mut self) {
        self.lane_divider_x = None;
        self.candles_right = None;
        self.sides = Default::default();
        self.indicator_legend = None;
        self.chart_rect = None;
        self.area = None;
        self.side_row = None;
        self.docked = false;
        self.price_gutter = None;
        self.time_strip = None;
        self.lane_time_strip = None;
        self.last_price = None;
        self.lane_reference_ms = None;
        self.auto_range = None;
        self.chart_height = 1.0;
        self.chart_top = 0.0;
        self.chart_area = None;
        self.bands.clear();
        self.plot_area = None;
    }

    /// Discard indicator geometry while a pane has no bars to draw, keeping
    /// `area` for `observe_connection` / `empty_panes_rect` and `chart_area`
    /// for scene readbacks.
    pub fn clear_empty(&mut self) {
        self.indicator_legend = None;
        self.bands.clear();
    }

    /// Immutable geometry from the last completed paint, never a fresh carve.
    #[must_use]
    pub fn cached_bands(&self) -> &[Band] {
        &self.bands
    }
}
