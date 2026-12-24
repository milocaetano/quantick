//! The pane's two halves, each on its own frame: the trail's candles and book
//! history, and the tape. While the worker answers both with one frame they
//! share it; once their frames differ, what one half keeps, shows or fades is
//! never the other's.
use std::sync::Arc;

use quantick_backpressure::worker::WorkerThreads;
use quantick_orderflow::LaneSide;
use quantick_orderflow::engine::{BookPublished, ProjectionRequest, VisibleOrderflow};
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
