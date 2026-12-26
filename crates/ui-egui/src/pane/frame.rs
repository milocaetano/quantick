//! What the last draw measured — the geometry the passes outside it ask for.
//!
//! A pane's input pass runs *before* its draw pass, and several things that are
//! neither pass at all need a point on this pane: the scripted right-clicks of
//! `QUANTICK_CONTEXT_MENU`, the inspector's placement, the tab's shared-drawing
//! projection. All of them want the rect the draw actually used, and computing
//! it a second time is how two answers start to disagree.
//!
//! So the draw publishes what it measured here and everything else reads it.
//! Grouped rather than spread across [`super::ChartPane`] because they share
//! one lifetime — written by one pass, read until the next — and one meaning:
//! every field is *where something was last frame*, never what it should be.
//! The `last_` prefix each of them used to carry is this struct's name now.

use eframe::egui;
use quantick_chart::axis_scene::LastPrice;
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PixelRect;
use quantick_chart::price_tag::RowChip;
use quantick_ui_model::layout_button::Foot;

use crate::bands::Bands;
use crate::scene_painter::EguiRect as _;

/// The geometry the last draw published. See the module docs.
///
/// Not `Debug` or `Clone`, for the same reason [`super::ChartPane`] is
/// neither: a pane is a place, not a value, and the bands it last painted
/// hold no cheaper copy than the draw that produced them.
pub struct PaneFrame {
    pub axis_metrics: quantick_appearance::AxisMetrics,
    /// The lane's divider last frame, and the handle that resizes it: `None` means
    /// no lane. The input pass runs before the draw computes it.
    pub lane_divider_x: Option<f32>,
    /// Where the candles ended last frame: the divider, or a closed tape's rail.
    pub candles_right: Option<f32>,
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
    /// The controls the pane's header line and capsules painted last, for the
    /// scene.
    pub header_controls: crate::pane_header::PaintedControls,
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
    pub(super) lane_reference_ms: Option<i64>,
    /// Last frame's auto-fit price range, for pixel↔price maths in the input
    /// handler (which runs before the draw computes it).
    pub auto_range: Option<(f64, f64)>,
    /// Last frame's flip reference: the span the price gutter's expanding
    /// drag counts [`FLIP_SPAN_FACTOR`](crate::price_view::FLIP_SPAN_FACTOR)
    /// of before the chart turns over — the visible bars' fit, never
    /// narrower than [`Self::auto_range`]'s.
    pub(super) flip_span: Option<f64>,
    /// Last frame's chart height. See [`Self::auto_range`].
    pub chart_height: f32,
    /// Last frame's chart top. See [`Self::auto_range`].
    pub chart_top: f32,
    /// The chart pane from the last frame (excludes axes and the live lane),
    /// for inspector placement and manager centring.
    pub chart_area: Option<PixelRect>,
    /// The bands the last [`super::ChartPane::draw_chart`] painted, kept for
    /// the passes that run outside it: the tab's shared-drawing projection and
    /// the inspector's "which band is this on". Reused every frame rather than
    /// rebuilt, so the draw pass allocates no container.
    pub(super) bands: Bands,
    /// The raw canvas area the last frame split into chart, panes and gutters.
    /// Kept so a caller that needs a band it does not otherwise see — the pane
    /// axis tests aiming a drag at a pane's own gutter — asks `plot_split` for
    /// it rather than re-deriving the layout and drifting from it.
    pub plot_area: Option<PixelRect>,
    /// Where the last draw put the picked trade's marks: a click on one keeps the pick.
    pub(super) picked_trade: Option<[[f32; 2]; 2]>,
}

impl PaneFrame {
    /// What the layout button and the last price leave of a `strip` of the time row to its
    /// other marks.
    pub(super) fn time_text(&self, strip: egui::Rect) -> FlowRect {
        let chip = self.last_price.as_ref().and_then(|last| last.chip.as_ref());
        RowChip::beside(
            chip,
            crate::scene_painter::flow_rect(self.past_button(strip)),
        )
    }

    /// `strip`, a part of the time row, from where the layout button ends.
    pub(super) fn past_button(&self, strip: egui::Rect) -> egui::Rect {
        let free = (self.area).map_or(strip.left(), |area| area.left + self.button_px);
        strip.with_min_x(free.clamp(strip.left(), strip.right().max(strip.left())))
    }

    /// What the layout button is placed by, once the pane was drawn.
    pub(crate) fn foot(&self) -> Option<Foot> {
        let (time, pane) = (self.time_strip, self.area?);
        let chip = self.last_price.as_ref().and_then(|last| last.chip.as_ref());
        let free = |strip: PixelRect| {
            RowChip::beside(chip, crate::scene_painter::flow_rect(strip.egui())).right
        };
        Some(Foot {
            pane,
            plot: self.chart_rect?,
            time,
            free_to: time.map_or(pane.right, free),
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
            lane_divider_x: None,
            candles_right: None,
            indicator_legend: None,
            chart_rect: None,
            area: None,
            side_row: None,
            docked: false,
            header_controls: Default::default(),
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
    pub(crate) fn clear_hidden(&mut self) {
        self.header_controls.clear();
        self.lane_divider_x = None;
        self.candles_right = None;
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

    /// Immutable geometry from the last completed paint, never a fresh carve.
    pub(crate) fn cached_bands(&self) -> &[crate::bands::Band] {
        &self.bands
    }
}
