//! The pane's adapter onto the annotate tier in
//! `quantick_control_handlers::annotate`: each pane's series and marks (the
//! tabs are lent in `app/workspace_calls.rs`). What a call parses, resolves,
//! places, refuses and answers is decided there.

use quantick_control_handlers::annotate::AnnotatedPane;
#[cfg(test)]
pub(crate) use quantick_control_handlers::annotate::annotated_side;

use crate::{
    drawings::{self, Drawings},
    pane::ChartPane,
};

impl AnnotatedPane for ChartPane {
    fn drawing_scope_ready(&self) -> bool {
        self.layout.drawing_scope_ready()
    }
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn layout_id(&self) -> Option<u64> {
        ChartPane::layout_id(self).map(|id| id.0)
    }
    fn pagination_revision(&self) -> u64 {
        self.core.pagination_revision()
    }
    fn slots(&self) -> usize {
        self.core.slots()
    }
    fn slot_at_time(&self, time_ms: i64) -> Option<usize> {
        self.core.slot_at_time(time_ms)
    }
    fn slot_open_time(&self, slot: usize) -> Option<i64> {
        self.core.slot_open_time(slot)
    }
    fn anchor_time(&self, bar: f32) -> Option<i64> {
        self.series_read().anchor_time(bar)
    }
    fn stamp(&self, point: &mut drawings::ChartPoint) {
        self.series_read().stamp(point);
    }
    fn drawings(&self) -> &Drawings {
        &self.drawings
    }
    fn drawings_mut(&mut self) -> &mut Drawings {
        let core = &mut self.core;
        core.drawings
            .set_text_spacing(core.model.viewport.px_per_bar());
        &mut core.drawings
    }
    /// The tab sweeps what rode a removed drawing on this same frame
    /// ([`crate::tab::Tab::apply_strategy_cleanup`]); a pane holds none.
    fn sweep_orphans(&mut self) {}
    fn band_refusal(&self, band: &drawings::DrawingBand) -> Option<&'static str> {
        ChartPane::band_refusal(self, band)
    }
}
