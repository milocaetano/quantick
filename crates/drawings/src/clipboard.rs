//! Copy insertion for chart drawings: paste and Duplicate share this
//! normalization, so there is one kind of copy.

use crate::{Drawing, DrawingId, DrawingScope, DrawingTool, Drawings};

impl Drawings<DrawingTool> {
    /// Paste a drawing snapshot as one undo entry and return its fresh id. The
    /// snapshot need not come from this store.
    #[must_use]
    pub fn paste(&mut self, drawing: &Drawing<DrawingTool>, offset_bars: f32) -> DrawingId {
        let before = self.snapshot();
        let mut copy = drawing.clone();
        // A new object: its own identity and the next generated name, never
        // the original's (one name per object).
        copy.id = self.alloc_id();
        copy.durable_identity = None;
        copy.name = Some(self.take_name(copy.tool));
        for point in &mut copy.points {
            point.bar += offset_bars;
            // Keeping the source's market instants would snap the offset copy
            // back onto the original after a re-cut, seek, or reconnect.
            point.time_ms = None;
            point.time_projected = false;
        }
        copy.locked = false;
        // Scope stays the source's; without instants an all-timeframes copy
        // stays on this chart until a drag dates it. Nothing predates pinning.
        if copy.legacy_unpinned {
            copy.scope = DrawingScope::ThisChart;
        }
        copy.legacy_unpinned = false;
        // It belongs to the layout it lands in, and to that layout alone.
        copy.layout = self.new_mark_layout(copy.id);
        copy.all_windows = false;
        let id = copy.id;
        self.items.push(copy);
        // Its look was dressed for the source's canvas.
        self.wear_ground();
        self.select(Some(self.items.len() - 1));
        self.record(before);
        id
    }
}
