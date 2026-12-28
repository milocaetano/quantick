//! Placement rules: how a new object is drafted anchor by anchor, and how an
//! object already on the chart is re-anchored, translated or shifted. The
//! collection and its undo history live in [`super::collection`].

use crate::{
    ChartPoint, Drawing, DrawingBand, DrawingPayload, DrawingScope, DrawingTool, Drawings,
    Duplicated, NewDrawing,
};
use quantick_engine::invariant::Invariant;
// Named only by the test-side placement shorthands below.
#[cfg(any(test, feature = "test-support"))]
use crate::DrawingStyle;

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;

impl Drawings<DrawingTool> {
    /// [`Self::place_with`] with the tool's stock look: a test-side shorthand.
    #[cfg(any(test, feature = "test-support"))]
    pub fn place(&mut self, tool: DrawingTool, point: ChartPoint) -> bool {
        self.place_on(tool, &DrawingBand::Price, point)
    }

    /// [`Self::place`] on a named band.
    #[cfg(any(test, feature = "test-support"))]
    pub fn place_on(&mut self, tool: DrawingTool, band: &DrawingBand, point: ChartPoint) -> bool {
        self.place_with(tool, band, point, |tool| {
            NewDrawing::explicit(DrawingStyle::default(), tool.default_payload())
        })
    }

    /// Start a draft of `tool` on `band` from `points`, opening with
    /// `opening`. Refused while a draft is held, so the trader's work in
    /// progress stands, and when `points` would finish the object rather
    /// than draft it. Answers whether every point landed in the draft.
    pub fn seed_draft(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        points: &[ChartPoint],
        opening: NewDrawing,
    ) -> bool {
        if self.draft.is_some() || points.len() >= tool.required_points() {
            return false;
        }
        let mut opening = Some(opening);
        for point in points {
            self.place_with(tool, band, *point, |_| {
                opening.take().invariant("one opening look per draft")
            });
        }
        self.draft_len() == points.len()
    }

    /// `Self::place` with a caller-chosen look for a new draft: how the app
    /// applies the trader's saved defaults to newly created objects only.
    pub fn place_with(
        &mut self,
        tool: DrawingTool,
        band: &DrawingBand,
        point: ChartPoint,
        new_drawing: impl FnOnce(DrawingTool) -> NewDrawing,
    ) -> bool {
        if self.draft.as_ref().is_none_or(|draft| draft.tool != tool) {
            let fresh = new_drawing(tool);
            let id = self.alloc_id();
            let layout = self.new_mark_layout(id);
            self.draft = Some(Drawing {
                id,
                author: None,
                name: None,
                tool,
                points: Vec::with_capacity(tool.required_points()),
                // The band the *first* anchor landed in owns the whole object.
                band: tool.band_for(band),
                style: fresh.style,
                look: fresh.look,
                locked: false,
                hidden: false,
                scope: DrawingScope::default(),
                layout,
                all_windows: false,
                legacy_unpinned: false,
                magnet: false,
                foreign_market: false,
                off_series: false,
                saved_frame: false,
                durable_identity: None,
                origin: None,
                payload: fresh.payload,
            });
        }
        let draft = self.draft.as_mut().invariant("draft was installed above");
        draft.bind_text_zoom(self.text_spacing);
        draft.points.push(point);
        // A freehand draft (no anchor count) is finished by `finish_draft`.
        if tool.required_points() > 0 && draft.points.len() == tool.required_points() {
            let before = self.snapshot();
            let placed = self.draft.take().invariant("draft has points");
            let placed = self.named(placed);
            self.items.push(truthful_scope(placed));
            self.select(Some(self.items.len() - 1));
            // Placing releases hide-all, in the placement's one undo entry.
            self.all_hidden = false;
            self.record(before);
            true
        } else {
            false
        }
    }

    pub fn cancel_draft(&mut self) {
        self.draft = None;
    }

    /// Finish a freehand draft on the release. A stroke of fewer than two
    /// points is dropped rather than stored as an invisible object.
    pub fn finish_draft(&mut self) -> bool {
        let Some(draft) = self.draft.take() else {
            return false;
        };
        if draft.points.len() < 2 {
            return false;
        }
        let before = self.snapshot();
        let draft = self.named(draft);
        self.items.push(truthful_scope(draft));
        self.select(Some(self.items.len() - 1));
        // As a clicked placement: releases hide-all, in the one undo entry.
        self.all_hidden = false;
        self.record(before);
        true
    }

    /// Backspace during placement: drop the last placed anchor; dropping the
    /// only one cancels the draft.
    pub fn remove_last_draft_anchor(&mut self) {
        if let Some(draft) = &mut self.draft {
            draft.points.pop();
            if draft.points.is_empty() {
                self.draft = None;
            }
        }
    }

    /// Duplicate the selected object as one undo entry: the copy lands
    /// `offset_bars` to the right, unlocked, and becomes the selection. The
    /// pair lets the layer above carry what rides the drawing (a band's bot).
    #[must_use]
    pub fn duplicate_selected(&mut self, offset_bars: f32) -> Option<Duplicated> {
        let index = self.selected().filter(|&index| index < self.items.len())?;
        let source = self.items[index].id;
        let drawing = self.items[index].clone();
        let copy = self.paste(&drawing, offset_bars);
        Some(Duplicated { source, copy })
    }

    /// Re-express every anchor against a series that was cut again (timeframe
    /// or bar-kind switch, replay seek, reconnect, symbol change) through the
    /// market instant it captured at placement.
    ///
    /// `slot_of` answers where an instant sits on the new series, or `None`
    /// when the series does not reach it: that anchor parks on slot 0 and the
    /// object is flagged [`Drawing::off_series`]. An undated anchor (dropped
    /// past the newest bar) keeps its distance past the end, except in a mark
    /// just read from the file ([`Drawing::saved_frame`]). A projected time
    /// ([`ChartPoint::time_projected`]) counts as an instant only up to
    /// `dated_until` (`PaneSeriesRead::projected_dated_until`); later, it is
    /// treated as undated. Runs once per re-cut, over every copy of the
    /// objects, undo stacks included.
    pub fn reanchor(
        &mut self,
        old_slots: usize,
        new_slots: usize,
        dated_until: i64,
        slot_of: impl Fn(i64) -> Option<f32>,
    ) {
        self.each_copy(|items| {
            for drawing in items {
                reanchor_drawing(drawing, (old_slots, new_slots), dated_until, &slot_of);
            }
        });
    }

    /// Re-ask the series for the marks it could not reach, once older history
    /// has arrived in front of it. Only [`Drawing::off_series`] objects are
    /// re-asked; the rest keep their exact spot. Runs once per history
    /// arrival; `dated_until` as for [`Self::reanchor`].
    pub fn resettle_off_series(&mut self, dated_until: i64, slot_of: impl Fn(i64) -> Option<f32>) {
        self.each_copy(|items| {
            for drawing in items.iter_mut().filter(|drawing| drawing.off_series) {
                // Same length either side: undated anchors already shifted.
                reanchor_drawing(drawing, (0, 0), dated_until, &slot_of);
            }
        });
    }

    /// Every copy of the objects a change of bar space has to reach: the live
    /// items, the draft, the undo and redo snapshots and a gesture's baseline,
    /// so undoing later never resurrects a stale bar space.
    pub(crate) fn each_copy(&mut self, mut apply: impl FnMut(&mut [Drawing<DrawingTool>])) {
        apply(&mut self.items);
        if let Some(draft) = self.draft.as_mut() {
            apply(std::slice::from_mut(draft));
        }
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            apply(&mut entry.items);
        }
        if let Some(baseline) = &mut self.gesture_baseline {
            apply(&mut baseline.items);
        }
    }

    /// Mark every object, undo stacks included, as belonging to a market this
    /// tab no longer shows. Called on the one transition that changes the
    /// instrument under the marks; later placements start clean.
    pub fn mark_market_changed(&mut self) {
        let mark = |items: &mut [Drawing<DrawingTool>]| {
            for drawing in items {
                drawing.foreign_market = true;
            }
        };
        mark(&mut self.items);
        if let Some(draft) = self.draft.as_mut() {
            mark(std::slice::from_mut(draft));
        }
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            mark(&mut entry.items);
        }
        if let Some(baseline) = &mut self.gesture_baseline {
            mark(&mut baseline.items);
        }
    }

    /// Rewrite the market instants behind one object's anchors after a move
    /// that changed their bar positions ([`Self::translate_selected`], the
    /// nudge), so shared twins follow. The pane names each instant
    /// (`PaneSeriesRead::stamp`).
    pub fn restamp(&mut self, index: usize, stamp: impl FnMut(&mut ChartPoint)) {
        if let Some(drawing) = self.items.get_mut(index) {
            drawing.points.iter_mut().for_each(stamp);
        }
    }

    // No `clear`: a re-cut re-expresses anchors (`reanchor`); a drawing leaves
    // only by an undoable delete.

    pub fn shift_bars(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        let delta = delta as f32;
        let shift = |items: &mut Vec<Drawing<DrawingTool>>| {
            for drawing in items {
                for point in &mut drawing.points {
                    point.bar += delta;
                }
            }
        };
        shift(&mut self.items);
        if let Some(draft) = &mut self.draft {
            for point in &mut draft.points {
                point.bar += delta;
            }
        }
        // History snapshots hold the same bar-index coordinates: shift them too.
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            shift(&mut entry.items);
        }
        if let Some(baseline) = &mut self.gesture_baseline {
            shift(&mut baseline.items);
        }
    }

    /// Rigid translation of the selected object. Locked geometry stays put.
    pub fn translate_selected(&mut self, delta_bar: f32, delta_price: f64) {
        let Some(drawing) = self.selected_mut() else {
            return;
        };
        if drawing.locked {
            return;
        }
        let before = drawing.points.clone();
        for point in &mut drawing.points {
            point.bar += delta_bar;
            point.price += delta_price;
        }
        reanchor_payload(drawing, &before);
    }

    /// Move one anchor of one object. Locked geometry stays put.
    pub fn move_anchor(
        &mut self,
        drawing_index: usize,
        point_index: usize,
        point: ChartPoint,
    ) -> bool {
        let Some(drawing) = self.items.get_mut(drawing_index) else {
            return false;
        };
        if drawing.locked {
            return false;
        }
        let before = drawing.points.clone();
        let Some(anchor) = drawing.points.get_mut(point_index) else {
            return false;
        };
        *anchor = point;
        reanchor_payload(drawing, &before);
        true
    }

    /// Replace one object's payload (a handle that sets an extent no anchor
    /// holds). Locked objects stay put.
    pub fn set_payload(&mut self, drawing_index: usize, payload: Box<dyn DrawingPayload>) -> bool {
        let Some(drawing) = self.items.get_mut(drawing_index) else {
            return false;
        };
        if drawing.locked {
            return false;
        }
        drawing.payload = payload;
        true
    }

    /// Replace every anchor of one object at once (a tool-owned handle drag).
    /// Refused for locked geometry or a mismatched anchor count.
    pub fn set_points(&mut self, drawing_index: usize, points: &[ChartPoint]) -> bool {
        let Some(drawing) = self.items.get_mut(drawing_index) else {
            return false;
        };
        if drawing.locked || drawing.points.len() != points.len() {
            return false;
        }
        let before = std::mem::take(&mut drawing.points);
        drawing.points.extend_from_slice(points);
        reanchor_payload(drawing, &before);
        true
    }
}

/// Let the tool carry its payload across an anchor move: the one place every
/// move passes through.
fn reanchor_payload(drawing: &mut crate::Drawing<DrawingTool>, before: &[ChartPoint]) {
    if let Some(payload) =
        drawing
            .tool
            .reanchored_payload(drawing.payload.as_ref(), before, &drawing.points)
    {
        drawing.payload = payload;
    }
}

/// One object re-expressed against a re-cut series of `new_slots` that held
/// `old_slots`, setting [`Drawing::off_series`]. A mark still in its file's
/// bar space ([`Drawing::saved_frame`]) has no known `old_slots`: its undated
/// anchors move with its first dated anchor instead.
fn reanchor_drawing<T>(
    drawing: &mut Drawing<T>,
    slots: (usize, usize),
    dated_until: i64,
    slot_of: &impl Fn(i64) -> Option<f32>,
) {
    let saved_frame = std::mem::take(&mut drawing.saved_frame);
    let reference = drawing
        .points
        .iter()
        .find_map(|point| Some((point.bar, dated(point, dated_until)?)));
    let Some((saved_bar, time)) = reference.filter(|_| saved_frame) else {
        // Undated throughout, a saved mark has neither an instant nor a
        // known end to measure from: it keeps the bars it was saved at.
        let slots = if saved_frame { (0, 0) } else { slots };
        drawing.off_series = reanchor_points(&mut drawing.points, slots, dated_until, slot_of);
        return;
    };
    let landed = slot_of(time);
    let shift = landed.unwrap_or(0.0) - saved_bar;
    let undated = drawing
        .points
        .iter_mut()
        .filter(|point| dated(point, dated_until).is_none());
    for point in undated {
        point.bar += shift;
    }
    // Undated anchors moved above: no change of length here.
    drawing.off_series = reanchor_points(&mut drawing.points, (0, 0), dated_until, slot_of);
    // Parked on slot 0, the reference has not left the file's frame yet:
    // the history that settles it later must carry the undated anchors too.
    drawing.saved_frame = landed.is_none();
}

/// The instant a re-cut asks the series for `point` by: its time, unless
/// that time is projected past `dated_until` (see [`Drawings::reanchor`]).
fn dated(point: &ChartPoint, dated_until: i64) -> Option<i64> {
    point
        .time_ms
        .filter(|&time| !point.time_projected || time <= dated_until)
}

/// Anchors re-expressed against a re-cut series of `new_slots` that held
/// `old_slots`: each onto its instant's slot, or with no instant by however
/// many slots the series grew. `true` when an instant is off the new series
/// (that anchor parks on slot 0). `dated_until` as for [`Drawings::reanchor`].
pub fn reanchor_points(
    points: &mut [ChartPoint],
    (old_slots, new_slots): (usize, usize),
    dated_until: i64,
    slot_of: &impl Fn(i64) -> Option<f32>,
) -> bool {
    #[allow(clippy::cast_precision_loss)]
    let past_end = new_slots as f32 - old_slots as f32;
    let mut off_series = false;
    for point in points {
        let Some(time) = dated(point, dated_until) else {
            point.bar += past_end;
            continue;
        };
        match slot_of(time) {
            Some(slot) => point.bar = slot,
            None => {
                off_series = true;
                point.bar = 0.0;
            }
        }
    }
    off_series
}

/// A mark is for all timeframes by default only when it can be: an anchor
/// without a market instant (dropped past the newest bar) has no place on
/// another cut, so the object opens kept to its chart, and says so.
pub(crate) fn truthful_scope<T>(mut drawing: Drawing<T>) -> Drawing<T> {
    if !drawing.shareable() {
        drawing.scope = DrawingScope::ThisChart;
    }
    drawing
}
