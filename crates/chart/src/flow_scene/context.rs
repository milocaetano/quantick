//! The order-flow renderer's per-frame input: what every layer's scene is
//! built from. Each builder reads the same [`ProjectedLayout`] questions —
//! `x`, `y`, `band`, `pane`, `layer_clip` — so the map, the bubbles and the
//! on-demand pointer resolver cannot grow two pixel mappings.

use crate::flow_geometry::ProjectedLayout;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{
    CarriedTape, PastTape, TapeDotFrame, TapeDotMemory, TapeFrameInputs, TapeOverlay,
    TapeRebuildRunner, TapeRebuilds,
};
use quantick_orderflow::{AggressionPrimitive, HeatmapProjection, LiveEdge, PriceWindow};
use std::cell::RefCell;
use std::sync::Arc;

/// A pane's tape rebuilds, whatever runs them.
pub trait TapeProjector {
    /// The tape frame for `frame`, reconciled in it or drawn from the retained
    /// groups while larger work runs.
    fn project(
        &self,
        memory: &RefCell<TapeDotMemory>,
        frame: TapeFrameInputs<'_>,
    ) -> Option<TapeDotFrame>;
}

impl<R: TapeRebuildRunner> TapeProjector for RefCell<TapeRebuilds<R>> {
    fn project(
        &self,
        memory: &RefCell<TapeDotMemory>,
        frame: TapeFrameInputs<'_>,
    ) -> Option<TapeDotFrame> {
        self.borrow_mut().project(&mut memory.borrow_mut(), frame)
    }
}

/// Complete input shared by the independently callable rendering layers.
#[derive(Clone, Copy)]
pub struct RenderContext<'a> {
    pub projection: &'a HeatmapProjection,
    pub layout: ProjectedLayout<'a>,
    pub style: &'a OrderflowRenderStyle,
    pub tape_time: Option<(LiveEdge, i64)>,
    pub tape_prices: Option<PriceWindow>,
    pub tape_memory: Option<&'a RefCell<TapeDotMemory>>,
    pub tape_rebuilds: Option<(&'a dyn TapeProjector, &'a Arc<HeatmapProjection>)>,
    /// Set for a tape held in the past, with the cells the worker read there
    /// once it has: its dots come from the groups of `tape_memory`.
    pub past_tape: Option<Option<&'a PastTape>>,
    /// The dots last projected, moved onto this frame's clock and axis in
    /// place of a projection ([`CarriedTape::onto`]).
    pub carried: Option<&'a CarriedTape>,
    pub tape_overlay: Option<&'a Arc<TapeOverlay>>,
    /// The frame's verdict on its current book (`VisibleOrderflow::current_book_live`).
    pub current_book_live: bool,
    /// The market's clock while the pane's tape follows it
    /// ([`FlowFrame::now_ms`](super::heatmap::FlowFrame::now_ms)).
    pub now_ms: Option<i64>,
    /// The bubbles this frame already placed ([`super::pane::painted_bubbles`]):
    /// its tape is read from them instead of projected again.
    pub painted: Option<&'a super::bubbles::PaintedBubbles>,
    /// `(from_ms, to_ms)` of each stretch the feed confirmed it never
    /// delivered, oldest first.
    pub feed_gaps: &'a [(i64, i64)],
}

impl<'a> RenderContext<'a> {
    #[must_use]
    pub fn new(
        projection: &'a HeatmapProjection,
        layout: ProjectedLayout<'a>,
        style: &'a OrderflowRenderStyle,
    ) -> Self {
        Self {
            projection,
            layout: ProjectedLayout {
                tape_geometry: quantick_orderflow::projection::TapeHorizontalGeometry::from_style(
                    style,
                    layout.lane_width_px,
                    layout.chart_rect.height(),
                ),
                ..layout
            },
            style,
            tape_time: None,
            tape_prices: None,
            tape_memory: None,
            tape_rebuilds: None,
            past_tape: None,
            carried: None,
            tape_overlay: None,
            current_book_live: true,
            now_ms: None,
            painted: None,
            feed_gaps: &[],
        }
    }

    /// Draw the tape held in the past from the groups its memory keeps.
    #[must_use]
    pub fn with_past_tape(mut self, past: Option<Option<&'a PastTape>>) -> Self {
        self.past_tape = past;
        self
    }

    /// Move `carried`'s dots onto this frame instead of projecting the tape.
    #[must_use]
    pub fn with_carried(mut self, carried: Option<&'a CarriedTape>) -> Self {
        self.carried = carried;
        self
    }

    /// The market's clock, which the book's age is read against.
    #[must_use]
    pub fn with_clock(mut self, now_ms: Option<i64>) -> Self {
        self.now_ms = now_ms;
        self
    }

    /// Whether the pane holds the frame's current book current: only then
    /// are its rows stretched over the tape.
    #[must_use]
    pub fn with_current_book_live(mut self, live: bool) -> Self {
        self.current_book_live = live;
        self
    }

    /// Reproject factual tape prices against the axis being painted now,
    /// before visibility and overlap decisions use their screen positions.
    #[must_use]
    pub fn with_tape_price_range(mut self, range: (f64, f64)) -> Self {
        self.tape_prices = PriceWindow::from_f64_range(range);
        self
    }

    /// Reposition a cached tape against this frame's supplied market clock.
    #[must_use]
    pub fn with_tape_time(mut self, edge: LiveEdge, dot_window_ms: i64) -> Self {
        self.tape_time = Some((edge, dot_window_ms));
        self
    }

    /// Keep closed tape membership in the pane that owns its source lifetime,
    /// with the accepted prints the frame carries beside its tape.
    #[must_use]
    pub fn with_tape_memory(
        mut self,
        memory: &'a RefCell<TapeDotMemory>,
        overlay: Option<&'a Arc<TapeOverlay>>,
    ) -> Self {
        self.tape_memory = Some(memory);
        self.tape_overlay = overlay;
        self
    }

    /// Run the tape's reconciliations too large for a frame beside it,
    /// drawing the retained groups until each lands; `projection` is the
    /// frame's own, shared with them.
    #[must_use]
    pub fn with_tape_rebuilds(
        mut self,
        rebuilds: Option<(&'a dyn TapeProjector, &'a Arc<HeatmapProjection>)>,
    ) -> Self {
        self.tape_rebuilds = rebuilds;
        self
    }

    /// Paint the bubbles `painted` placed, without projecting the tape again.
    #[must_use]
    pub fn with_painted(mut self, painted: Option<&'a super::bubbles::PaintedBubbles>) -> Self {
        self.painted = painted;
        self
    }

    /// Mark the stretches the feed never delivered on the tape.
    #[must_use]
    pub fn with_feed_gaps(mut self, gaps: &'a [(i64, i64)]) -> Self {
        self.feed_gaps = gaps;
        self
    }

    /// What the depth layers' scenes read of this frame.
    #[must_use]
    pub fn heat_frame(&self) -> super::heatmap::FlowFrame<'a> {
        super::heatmap::FlowFrame {
            projection: self.projection,
            layout: self.layout,
            style: self.style,
            current_book_live: self.current_book_live,
            now_ms: self.now_ms,
            strip: None,
        }
    }

    /// The aggressions this canvas draws as bubbles, in projection order:
    /// the display switches live in the painter, never in the projection
    /// ([`quantick_orderflow::projection::draws_bubble`]). Reads the raw style
    /// rather than the sanitized copy on purpose: `sanitized` never touches a
    /// display flag, so the filter costs no second clone per frame.
    pub fn bubbles(&self) -> impl Iterator<Item = &'a AggressionPrimitive> {
        let style = self.style;
        self.projection
            .aggressions
            .iter()
            .filter(move |mark| quantick_orderflow::projection::draws_bubble(style, mark))
    }
}
