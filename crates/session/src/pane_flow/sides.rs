//! The pane's two halves, each on its own frame: the trail's candles and book
//! history, and the tape. While the worker answers both with one frame they
//! share it; once their frames differ, what one half keeps, shows or fades is
//! never the other's.
use std::sync::Arc;

use quantick_appearance::scene::TextMeasure;
use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::flow_geometry::ProjectedLayout;
use quantick_chart::flow_scene::bubbles::PaintedBubbles;
use quantick_chart::flow_scene::pane::{self, BubblePass};
use quantick_chart::indicator_scene::SceneLayer;
use quantick_chart::orderflow_layers::bbo_lines_drawn;
use quantick_orderflow::LaneSide;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookPublished, ProjectionRequest, VisibleOrderflow};
use quantick_orderflow::frame_stages::{FrameStage, StageMarks};
use quantick_orderflow::kept_screen::PaintAsk;

use super::OrderflowPane;

/// The frame `side` keeps from this publication. A side shown keeps its own.
/// One hidden goes on learning from the other's only while both would ask for
/// the same thing, `alike`: the frame is then as much its own, and it opens on
/// it with nothing blank. Once they differ it learns nothing until shown.
pub(super) fn learned(
    published: &BookPublished,
    side: LaneSide,
    shown: bool,
    alike: bool,
) -> Option<&Arc<VisibleOrderflow>> {
    (published.frame_of(side)).filter(|_| shown || alike)
}

/// Whether both sides, shown or not, ask for the same thing.
pub(super) fn alike([trail, tape]: [&ProjectionRequest; 2]) -> bool {
    std::ptr::eq(trail, tape) || trail == tape
}

impl<T: WorkerThreads> OrderflowPane<T> {
    /// Open one paint of both halves' memories: the frame to paint the trail
    /// from, and the tape's when it is another one. `None` for the tape before
    /// it had a frame of its own: like the worker, it starts from the trail's.
    pub(super) fn open_sides(
        &mut self,
        ask: PaintAsk<impl IntoIterator<Item = i64>>,
        [trail, tape]: [bool; 2],
        alike: bool,
    ) -> [Option<Arc<VisibleOrderflow>>; 2] {
        let published = |side, shown| learned(&self.published, side, shown, alike);
        let candles = (self.kept).open_paint(ask, published(LaneSide::Trail, trail));
        let own = (self.kept_tape).open_paint(&self.kept, published(LaneSide::Tape, tape));
        [candles, own]
    }
}

/// Where the depth pass reads the window: the pointer, and the device's pixels
/// per point.
pub type OnScreen = (Option<[f32; 2]>, f32);

impl<T: WorkerThreads> OrderflowPane<T> {
    /// The depth pass over `frame`, the one [`Self::project_visible`] answered,
    /// and over the tape's own frame right of the divider when it has one
    /// ([`pane::depth_layers`], [`pane::depth_layers_apart`]). Places the
    /// bubbles the bubble pass then paints. Marks each stage on `marks`.
    pub fn depth_layers(
        &self,
        frame: &VisibleOrderflow,
        (layout, style): (ProjectedLayout<'_>, OrderflowRenderStyle),
        bubbles: ((f64, f64), bool),
        (pointer, pixels_per_point): OnScreen,
        marks: &mut dyn StageMarks,
    ) -> Vec<SceneLayer> {
        let pass = self.bubble_pass(frame, layout, style, bubbles);
        let placed = self.place_bubbles(&pass);
        marks.ended(FrameStage::BubblePlacement, None);
        let tape = self.tape_half(&pass);
        let held = self.held_heat(tape.as_ref().map_or(frame, |tape| tape.frame));
        let depth = |(frame, layout)| pane::DepthPass {
            frame,
            layout,
            style: &pass.style,
            kept: self.kept_flow(held.as_ref()),
            tape_live: self.tape_end().is_live(),
            pointer,
            bbo_lines: bbo_lines_drawn(self.cached_config()),
            price_range: bubbles.0,
            bubbles: placed.as_deref(),
            pixels_per_point,
        };
        let whole = depth((pass.frame, pass.layout));
        match &tape {
            None => pane::depth_layers(&whole, marks),
            Some(tape) => {
                let tape = depth((tape.frame, tape.layout));
                pane::depth_layers_apart(&whole, &tape, marks)
            }
        }
    }

    /// The bubble pass over the same frames as [`Self::depth_layers`]
    /// ([`pane::bubble_layers`], [`pane::bubble_layers_apart`]).
    pub fn bubble_layers(
        &self,
        frame: &VisibleOrderflow,
        (layout, style): (ProjectedLayout<'_>, OrderflowRenderStyle),
        bubbles: ((f64, f64), bool),
        measure: &dyn TextMeasure,
        fold_glyph: &str,
    ) -> Vec<SceneLayer> {
        let pass = self.bubble_pass(frame, layout, style, bubbles);
        let painted = self.painted_bubbles(&pass);
        let Some(tape) = self.tape_half(&pass) else {
            return pane::bubble_layers(&pass, &painted, measure, fold_glyph);
        };
        let trail = self.trail_half(&pass);
        pane::bubble_layers_apart(&trail, &tape, &painted, measure, fold_glyph)
    }

    /// `pass` for the candles' half alone.
    fn trail_half<'a>(&'a self, pass: &BubblePass<'a>) -> BubblePass<'a> {
        BubblePass {
            outgoing: self.outgoing_candles(),
            ..pass.clone()
        }
    }

    /// The bubbles of `pass`, each half's from its own frame.
    pub(super) fn project_halves(&self, pass: &BubblePass<'_>) -> PaintedBubbles {
        match self.tape_half(pass) {
            None => self.project_bubbles(pass),
            Some(tape) => pane::painted_apart(&self.trail_half(pass), self.project_bubbles(&tape)),
        }
    }

    /// The addresses of the frames a paint over `frame` draws, one a half,
    /// which the bubbles placed for them are kept under: the pane drops them
    /// at every projection, so one frame's bubbles never reach another's paint.
    pub(super) fn halves_key(&self, frame: &VisibleOrderflow) -> [usize; 2] {
        let tape = self.tape_frame.as_deref().unwrap_or(frame);
        [frame, tape].map(|frame| std::ptr::from_ref(frame).addr())
    }

    /// `pass`, the candles', for the tape's half alone: when the halves have
    /// a frame each, or stand on rectangles of their own.
    pub(super) fn tape_half<'a>(&'a self, pass: &BubblePass<'a>) -> Option<BubblePass<'a>> {
        let frame = self.tape_frame.as_deref().unwrap_or(pass.frame);
        let tape_edge = self.tape_edge(frame);
        let apart = !std::ptr::eq(frame, pass.frame) || pass.layout.sides_apart();
        apart.then(|| BubblePass {
            frame,
            layout: ProjectedLayout {
                first_bar_index: frame.first_bar_index,
                slot_count: frame.slot_count,
                ..pass.layout.on_tape_side()
            },
            carried: self.carried_dots(tape_edge, pass.price_range),
            tape_edge,
            ..pass.clone()
        })
    }

    /// The frame last painted at `x`, the tape's from its `divider` on.
    #[must_use]
    pub fn drawn_frame_at(&self, x: f32, divider: f32) -> Option<&Arc<VisibleOrderflow>> {
        let tape = self.tape_frame.as_ref().filter(|_| x >= divider);
        tape.or_else(|| self.drawn_frame())
    }
}
