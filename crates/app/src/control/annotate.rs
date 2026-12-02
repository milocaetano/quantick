//! The window's adapter onto the annotate tier in
//! `quantick_control_handlers::annotate`: which tabs and panes there are, the
//! look a fresh object opens with, and each pane's series and marks. What a
//! call parses, resolves, places, refuses and answers is decided there.

pub(crate) use quantick_control_handlers::annotate::annotated_side;
use quantick_control_handlers::annotate::{
    AnnotatePort, AnnotatedPane, PaneSide as AnnotatedSide, pane_side,
};

use crate::{
    app::control_host::ControlPort,
    drawings::{self, DrawingTool, Drawings, NewDrawing},
    pane::ChartPane,
};

impl AnnotatePort for dyn ControlPort {
    fn tab_count(&self) -> usize {
        self.tab_reads().tabs().len()
    }
    fn drawing_side(&self, index: usize) -> AnnotatedSide {
        annotated_side(self.tab_reads().tabs()[index].drawing_side())
    }
    fn time_pane_count(&self, index: usize) -> usize {
        self.tab_reads().tabs()[index].time_panes.len()
    }
    fn sides(&self, index: usize) -> Vec<AnnotatedSide> {
        self.tab_reads().tabs()[index]
            .sides()
            .map(annotated_side)
            .collect()
    }
    fn new_drawing(&self, index: usize, side: AnnotatedSide, tool: DrawingTool) -> NewDrawing {
        self.tab_reads().new_drawing(index, pane_side(side), tool)
    }
    fn pane_mut(&mut self, index: usize, side: AnnotatedSide) -> &mut dyn AnnotatedPane {
        self.tabs_mut().pane_mut(index, pane_side(side))
    }
}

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

impl quantick_control_handlers::drawing_position::DrawingDefaultsPort
    for dyn crate::app::control_host::ControlPort
{
    fn drawing_defaults(&mut self) -> &mut dyn quantick_drawings::PresetHost {
        self.workspace_calls().drawing_presets()
    }
}
