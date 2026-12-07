//! Marks shared between the panes of one tab. Two panes cut the same trades
//! into different bars, so the only shared coordinate is each anchor's market
//! timestamp (`docs/ux/drawing-tools-2026-08.md` §D7): everything here speaks
//! market time and price. The read side runs on the last frame's geometry; the
//! write side is [`SharedMarksMut`], which lands an edit on the owning pane.

use quantick_workspace::layout_document::LayoutId;
use smallvec::SmallVec;

use super::band::{self, Band};
use super::pointer::PointerOutcome;
use super::projection::DrawingProjection;
use super::{
    DRAWING_ANCHOR_RADIUS_PX, DRAWING_DRAG_THRESHOLD_PX, DRAWING_SELECT_RADIUS_PX, GestureCursor,
    Mark, Marks, PaneGestures,
};
use crate::{
    AnchorSnap, ChartPoint, DrawContext, DrawingBand, MarkScene, Px, PxRect, TextMetrics,
    UNMEASURED, faded_style,
};

#[cfg(test)]
#[path = "shared_tests.rs"]
mod shared_tests;

/// What a pane resolved on *another* pane's shared marks this frame, in market
/// time and price; the owning pane turns them back into its own bar space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SharedEdit {
    Select(usize),
    /// Put one anchor at this instant and price. `time_projected`: the other
    /// chart projected the instant, and the anchor says so here too.
    MoveAnchor {
        index: usize,
        anchor: usize,
        time_ms: i64,
        price: f64,
        time_projected: bool,
    },
    /// Shift every anchor of the object by this much time and price.
    /// `time_projected`: the time was measured between instants the other
    /// chart projected, so an anchor it moves is projected from then on.
    Translate {
        index: usize,
        delta_ms: i64,
        delta_price: f64,
        time_projected: bool,
    },
}

/// A shared mark under the pointer, as the tab resolved it for one pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedPick {
    /// Which pane's store holds it. Explicit: with a context stack there is
    /// more than one "other pane".
    pub owner: PaneIndex,
    /// Its index in the owning pane's store.
    pub index: usize,
    /// Which handle was grabbed, or `None` for the body.
    pub anchor: Option<usize>,
    pub locked: bool,
    /// [`crate::Drawing::own_magnet`], read at the press and held for the
    /// gesture (`shared_drag_magnet`): this pane cannot read the owner's store
    /// mid-drag.
    pub magnet: bool,
    /// The tool's snap ([`crate::DrawingTool::anchor_snap`]), so the magnet
    /// reads the same candidates as on its own pane. Held with [`Self::magnet`].
    pub snap: AnchorSnap,
}

impl SharedPick {
    /// The mark at `index` of `owner`'s `marks`, taken by `anchor` (`None`
    /// for the body), with what its gesture holds of it from the press.
    #[must_use]
    pub fn of(owner: PaneIndex, marks: &Marks, (index, anchor): (usize, Option<usize>)) -> Self {
        let mark = &marks.items()[index];
        Self {
            owner,
            index,
            anchor,
            locked: mark.locked,
            magnet: mark.own_magnet(),
            snap: mark.tool.anchor_snap(),
        }
    }
}

/// The side holding a tab's drawing selection, which is not always the
/// `focused` one: inspector, keyboard and object manager follow the *object*.
/// One pane holds a selection at a time (the tab drops the taker's on
/// [`SharedEdit::Select`]), so `focused` is asked first, then the first other
/// of `sides` that `holds` one.
pub fn selection_side<S: Copy + PartialEq>(
    focused: S,
    sides: impl IntoIterator<Item = S>,
    holds: impl Fn(S) -> bool,
) -> S {
    if holds(focused) {
        return focused;
    }
    let mut others = sides.into_iter().filter(|side| *side != focused);
    others.find(|side| holds(*side)).unwrap_or(focused)
}

/// What a pane did to another pane's marks in one frame. The gesture flags
/// bracket the edits so a whole drag lands on the owning store as one undo
/// entry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SharedInteraction {
    /// The pane whose store this lands on. Carried with the gesture: by the
    /// release (`commit_gesture`) the pointer may be nowhere near the mark.
    pub owner: Option<PaneIndex>,
    pub edit: Option<SharedEdit>,
    pub begin_gesture: bool,
    pub commit_gesture: bool,
}

/// What the pointer is doing this frame, as the shared-mark handler needs it.
pub struct SharedPointer {
    pub position: Option<Px>,
    /// The band drawings live in on this pane, this frame. A press must land
    /// inside it; a running drag is clamped into it instead, since the canvas
    /// narrows by the inspector on the frame a press opens it (§D8).
    pub area: PxRect,
    /// Whether floating chrome is under the pointer. Read at press time only:
    /// a drag that started on the canvas keeps running across a panel.
    pub over_chrome: bool,
    pub pressed: bool,
    pub down: bool,
    pub released: bool,
    pub history_right: f32,
    pub total: usize,
    pub magnet: bool,
}

/// Where a pane sits in its tab: `0` is the flow pane, `1..` the context
/// stack, top to bottom. An address, not a left-to-right screen order.
pub type PaneIndex = usize;

/// A gesture a pane is running on another pane's mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SharedDrag {
    #[default]
    None,
    /// Dragging the whole object.
    Body { index: usize },
    /// Dragging one handle.
    Anchor { index: usize, anchor: usize },
}

impl SharedDrag {
    #[must_use]
    pub const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// A pane's marks as a paint reads them: the owning store and whether one of
/// them is in its text editor right now. Another pane's, for the mirror; the
/// pane's own, for [`DrawingProjection::band_scenes`].
#[derive(Clone, Copy)]
pub struct SharedSource<'a> {
    pub drawings: &'a Marks,
    /// The object on the source pane whose words are being typed, so the
    /// mirror does not paint its old words.
    pub content_editing: Option<usize>,
}

impl DrawingProjection<'_> {
    /// What a pointer at `pos` grabs among `source`'s shared marks in `band`:
    /// a handle anywhere first, then the topmost body, as on own objects. Only
    /// marks this pane, showing layout `viewer`, shows ([`Marks::lent_to`]).
    /// Runs on the last frame's cached projection (§D8).
    #[must_use]
    pub fn shared_pick_in(
        &self,
        (source, viewer): (&Marks, Option<LayoutId>),
        pos: Px,
        band: &Band,
        (history_right, total): (f32, usize),
    ) -> Option<(usize, Option<usize>)> {
        let scale = band.scale?;
        let mut body = None;
        for (index, drawing) in source.lent_to(viewer).rev() {
            if !band::drawing_in_band(drawing, band) {
                continue;
            }
            let Some((anchors, _)) = self.reproject(drawing) else {
                continue;
            };
            let points: SmallVec<[Px; 4]> = anchors
                .iter()
                .map(|anchor| self.drawing_screen_point(*anchor, history_right, total, &scale))
                .collect();
            let mut ctxt = DrawContext {
                appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
                payload: drawing.payload.as_ref(),
                anchors: &anchors,
                scale: &scale,
                px_per_bar: self.viewport.px_per_bar(),
                unit: band.unit(),
                primary_band: true,
                style: drawing.style,
                // The mirror also hides locked selection handles.
                selected: source.selected_id() == Some(drawing.id) && !drawing.locked,
                halo: false,
                content_editing: false,
                // A hit test sets no label.
                text: &UNMEASURED,
            };
            // Handle drags cross panes as "move anchor N", so a tool whose
            // handles are not its anchors offers none on the mirror.
            if let Some(anchor) = drawing.tool.hit_shared_handle(
                band.rect,
                &points,
                pos,
                DRAWING_ANCHOR_RADIUS_PX,
                &ctxt,
            ) {
                return Some((index, Some(anchor)));
            }
            if body.is_none()
                && drawing
                    .tool
                    .hit_test(band.rect, &points, pos, DRAWING_SELECT_RADIUS_PX, &ctxt)
            {
                // A locked mark's fill is no grip on the mirror: only strokes.
                if !drawing.locked
                    || super::projection::strokes_hit(drawing, band.rect, &points, pos, &mut ctxt)
                {
                    body = Some((index, None));
                }
            }
        }
        body
    }

    /// The scenes of the shared drawings that live on `source`, re-expressed
    /// on this pane through its own `slot_at_time` (§D7), each handed to
    /// `paint` with the band rect it clips to: the ones this pane, showing
    /// layout `viewer`, shows ([`Marks::lent_to`]). Costs nothing until a
    /// drawing is actually shared.
    pub fn shared_scenes(
        &self,
        (source, viewer): (SharedSource<'_>, Option<LayoutId>),
        bands: &[Band],
        (history_right, total): (f32, usize),
        (text, appearance): (&dyn TextMetrics, &quantick_appearance::ResolvedTheme),
        paint: &mut dyn FnMut(PxRect, &MarkScene),
    ) {
        for (index, drawing) in source.drawings.lent_to(viewer) {
            let Some((anchors, clamped)) = self.reproject(drawing) else {
                continue;
            };
            // A clamped anchor is off the end of this pane's series: fade it
            // rather than pretend it sits on the edge bar.
            let style = if clamped {
                faded_style(drawing.style)
            } else {
                drawing.style
            };
            // A value is portable only inside the same value space: a band
            // drawing appears here only where the same indicator does.
            for (band_index, band) in bands.iter().enumerate() {
                if !band::drawing_in_band(drawing, band) {
                    continue;
                }
                let Some(scale) = band.scale else {
                    continue;
                };
                // Stack-allocated: per-frame path, at most three anchors.
                let points: SmallVec<[Px; 4]> = anchors
                    .iter()
                    .map(|anchor| self.drawing_screen_point(*anchor, history_right, total, &scale))
                    .collect();
                // A mark selected here shows it here: it can be moved from this
                // pane (`PaneGestures::interact_shared`).
                let selected = source.drawings.selected_id() == Some(drawing.id);
                let ctxt = DrawContext {
                    appearance,
                    payload: drawing.payload.as_ref(),
                    anchors: &anchors,
                    scale: &scale,
                    px_per_bar: self.viewport.px_per_bar(),
                    unit: band.unit(),
                    primary_band: drawing.band != DrawingBand::AllBands || band_index == 0,
                    style,
                    selected,
                    halo: false,
                    content_editing: source.content_editing == Some(index),
                    text,
                };
                // Both halves, so a profile's histogram crosses too. The mirror
                // paints both over the candles: this pass runs after them.
                let mut scene = MarkScene::default();
                drawing
                    .tool
                    .paint_under(&mut scene, band.rect, style, &points, &ctxt);
                // Locked geometry shows no handles: its drag is refused.
                drawing.tool.paint(
                    &mut scene,
                    band.rect,
                    style,
                    &points,
                    &ctxt,
                    selected && !drawing.locked,
                );
                // A companion band's value axis is not the owner's: bind
                // only the time axis here, the owner's paint binds the rest.
                let spacing = crate::TextSpacing::horizontal(ctxt.px_per_bar);
                source.drawings.observe_scene(&mut scene, drawing, spacing);
                paint(band.rect, &scene);
            }
        }
    }
}

impl DrawingProjection<'_> {
    /// Re-express a foreign drawing's anchors in this pane's bar space, and
    /// whether any had to be clamped to an end of this pane's series.
    fn reproject(&self, drawing: &Mark) -> Option<(SmallVec<[ChartPoint; 4]>, bool)> {
        let slots = self.series.slots();
        if slots == 0 {
            return None;
        }
        let mut anchors = SmallVec::new();
        let mut clamped = false;
        for point in &drawing.points {
            let time = point.time_ms?;
            let slot = match self.series.slot_at_time(time) {
                Some(slot) => slot.min(slots - 1),
                // Before this pane's first bar: clamped to the oldest.
                None => {
                    clamped = true;
                    0
                }
            };
            // An instant past the newest bar runs on: a time chart on its fixed
            // interval, a projected time on this pane's pace, as on its own.
            let projected = point.time_projected;
            let projected = projected.then(|| self.series.projected_slot_at_time(time));
            let future = self.series.future_slot_at_time(time);
            if let Some(future) = future.or(projected.flatten()) {
                anchors.push(ChartPoint {
                    time_projected: point.time_projected,
                    ..ChartPoint::at_time(future + 0.5, point.price, Some(time))
                });
                continue;
            }
            // Past the end of the series: clamped only when the newest slot
            // is a *closed* bar that ended before the instant. A time inside
            // the forming bar is now; on an older slot it fell between bars.
            clamped |= slot == slots - 1
                && self
                    .series
                    .closed_bar(slot)
                    .is_some_and(|bar| bar.close_time < time);
            anchors.push(ChartPoint::at_time(
                slot as f32 + 0.5,
                point.price,
                Some(time),
            ));
        }
        Some((anchors, clamped))
    }
}

/// The owning pane's store beside the projection its instants resolve
/// through — the destination of an edit made from another pane.
pub struct SharedMarksMut<'a> {
    pub projection: DrawingProjection<'a>,
    pub drawings: &'a mut Marks,
}

impl SharedMarksMut<'_> {
    /// Name every anchor of the mark at `index` its market time as a move
    /// would (`PaneSeriesRead::stamp`). What an edit made without this pane's
    /// series (a width set by a call) settles through.
    pub fn restamp(self, index: usize) {
        let series = self.projection.series;
        self.drawings.restamp(index, |point| series.stamp(point));
    }

    /// Apply an edit another pane of this tab made to one of this pane's
    /// shared marks; its instants are resolved in this pane's bar space.
    pub fn apply_edit(self, edit: SharedEdit) {
        match edit {
            SharedEdit::Select(index) => self.drawings.select(Some(index)),
            SharedEdit::MoveAnchor {
                index,
                anchor,
                time_ms,
                price,
                time_projected,
            } => {
                let series = &self.projection.series;
                let Some(bar) = series.slot_of_anchor(time_ms, time_projected) else {
                    return;
                };
                let point = ChartPoint {
                    time_projected,
                    ..ChartPoint::at_time(bar, price, Some(time_ms))
                };
                self.drawings.move_anchor(index, anchor, point);
            }
            SharedEdit::Translate {
                index,
                delta_ms,
                delta_price,
                time_projected,
            } => self.translate(index, delta_ms, delta_price, time_projected),
        }
    }

    /// Move a whole shared object by an amount of market time (not bars) and
    /// price. Resolved in full before anything is written: if any anchor lands
    /// where this pane's series cannot reach, nothing moves. A projected time
    /// or delta makes the moved anchors projected: a guess is never exact.
    fn translate(self, index: usize, delta_ms: i64, delta_price: f64, projected: bool) {
        let Some(drawing) = self.drawings.items().get(index) else {
            return;
        };
        if drawing.locked {
            return;
        }
        let mut moved: SmallVec<[ChartPoint; 4]> = SmallVec::new();
        for point in &drawing.points {
            let Some(time) = point.time_ms.and_then(|time| time.checked_add(delta_ms)) else {
                return;
            };
            let time_projected = point.time_projected || (projected && delta_ms != 0);
            let Some(bar) = self.projection.series.slot_of_anchor(time, time_projected) else {
                return;
            };
            moved.push(ChartPoint {
                time_projected,
                ..ChartPoint::at_time(bar, point.price + delta_price, Some(time))
            });
        }
        for (anchor, point) in moved.into_iter().enumerate() {
            self.drawings.move_anchor(index, anchor, point);
        }
    }
}

/// The pointer's side of a gesture on another pane's mark: the press takes it,
/// travel past the drag threshold moves it, the release commits it.
impl PaneGestures {
    pub(super) fn interact_shared(
        &mut self,
        projection: &DrawingProjection<'_>,
        cached_bands: &[Band],
        shared_pick: Option<SharedPick>,
        outcome: &mut PointerOutcome,
        pointer: SharedPointer,
    ) {
        if self.begin_shared_drag(projection, cached_bands, shared_pick, outcome, &pointer) {
            return;
        }
        if !self.shared_drag.is_active() {
            if let Some(cursor) = shared_hover_cursor(&pointer, shared_pick) {
                outcome.set_cursor(cursor);
            }
            return;
        }
        // Shared cleanup intentionally precedes the combined consumed answer.
        if pointer.released {
            self.finish_shared_release(outcome);
            return;
        }
        if !pointer.down || !self.shared_threshold_crossed(pointer.position) {
            return;
        }
        // Held gestures clamp into the prior paint's carve; no future tick
        // instant is invented when the pointer has no market-time anchor.
        let Some(position) = pointer.position.map(|position| {
            Px::new(
                position.x.clamp(pointer.area.left(), pointer.area.right()),
                position.y.clamp(pointer.area.top(), pointer.area.bottom()),
            )
        }) else {
            return;
        };
        let magnet = pointer.magnet || self.shared_drag_magnet;
        let snap = self.shared_drag_snap;
        let Some(mark) =
            shared_mark_at(projection, cached_bands, &pointer, position, (magnet, snap))
        else {
            return;
        };
        self.advance_shared_drag(mark, outcome);
    }

    fn begin_shared_drag(
        &mut self,
        projection: &DrawingProjection<'_>,
        cached_bands: &[Band],
        shared_pick: Option<SharedPick>,
        outcome: &mut PointerOutcome,
        pointer: &SharedPointer,
    ) -> bool {
        if pointer.pressed
            && !pointer.over_chrome
            && let Some((position, pick)) = pointer
                .position
                .filter(|position| pointer.area.contains(*position))
                .zip(shared_pick)
        {
            // Selecting is not moving (§D9).
            outcome.shared.owner = Some(pick.owner);
            outcome.shared.edit = Some(SharedEdit::Select(pick.index));
            // A locked mark is selected, never held: its drag pans the chart.
            if pick.locked {
                return true;
            }
            self.shared_drag_owner = Some(pick.owner);
            self.shared_drag_pending_from = Some(position);
            self.shared_drag_magnet = pick.magnet;
            self.shared_drag_snap = pick.snap;
            let magnet = pointer.magnet || pick.magnet;
            self.shared_pointer_mark = shared_mark_at(
                projection,
                cached_bands,
                pointer,
                position,
                (magnet, pick.snap),
            );
            outcome.shared.begin_gesture = true;
            self.shared_drag = shared_drag_of(&pick, magnet);
            return true;
        }
        false
    }

    fn finish_shared_release(&mut self, outcome: &mut PointerOutcome) {
        outcome.shared.owner = self.shared_drag_owner;
        outcome.shared.commit_gesture = true;
        self.shared_drag = SharedDrag::None;
        self.shared_drag_owner = None;
        self.shared_drag_pending_from = None;
        self.shared_pointer_mark = None;
        self.shared_drag_magnet = false;
        self.shared_drag_snap = AnchorSnap::default();
    }

    fn shared_threshold_crossed(&mut self, position: Option<Px>) -> bool {
        if let Some(origin) = self.shared_drag_pending_from {
            let travelled = position
                .is_some_and(|position| (position - origin).length() >= DRAWING_DRAG_THRESHOLD_PX);
            if !travelled {
                return false;
            }
            self.shared_drag_pending_from = None;
        }
        true
    }

    /// `mark` is the dated point under the pointer ([`shared_mark_at`]).
    fn advance_shared_drag(&mut self, mark: ChartPoint, outcome: &mut PointerOutcome) {
        let Some(time_ms) = mark.time_ms else {
            return;
        };
        // Every edit belongs to the pane the gesture took hold of.
        outcome.shared.owner = self.shared_drag_owner;
        match self.shared_drag {
            SharedDrag::Anchor { index, anchor } => {
                outcome.shared.edit = Some(SharedEdit::MoveAnchor {
                    index,
                    anchor,
                    time_ms,
                    price: mark.price,
                    time_projected: mark.time_projected,
                });
                outcome.set_cursor(GestureCursor::Resize);
            }
            SharedDrag::Body { index } => {
                let last = self.shared_pointer_mark;
                if let Some((last, last_time)) = last.and_then(|last| Some((last, last.time_ms?))) {
                    outcome.shared.edit = Some(SharedEdit::Translate {
                        index,
                        delta_ms: time_ms - last_time,
                        delta_price: mark.price - last.price,
                        time_projected: mark.time_projected || last.time_projected,
                    });
                }
                outcome.set_cursor(GestureCursor::Move);
            }
            SharedDrag::None => {}
        }
        self.shared_pointer_mark = Some(mark);
    }
}

/// The gesture a press on a mirrored object starts. A magnetic bar-extreme
/// mark's body drag moves its one anchor, as on its own pane: a translate
/// would carry its offset from the old bar's extreme onto the new one.
pub(super) fn shared_drag_of(pick: &SharedPick, magnet: bool) -> SharedDrag {
    let index = pick.index;
    match pick.anchor {
        Some(anchor) => SharedDrag::Anchor { index, anchor },
        None if magnet && pick.snap.is_bar_extreme() => SharedDrag::Anchor { index, anchor: 0 },
        None => SharedDrag::Body { index },
    }
}

/// The point the pointer is on, dated (a projected time included), the
/// magnet read as the held object's own pane reads it: a level's over every
/// visible candle, a mark's at the bar's low or high, anything else's over
/// the candle under the pointer.
fn shared_mark_at(
    projection: &DrawingProjection<'_>,
    cached_bands: &[Band],
    pointer: &SharedPointer,
    position: Px,
    (magnet, snap): (bool, AnchorSnap),
) -> Option<ChartPoint> {
    let band = band::band_at(cached_bands, position)?;
    let snap = match snap {
        AnchorSnap::VisibleLevels | AnchorSnap::BarLow | AnchorSnap::BarHigh => snap,
        _ => AnchorSnap::Pointer,
    };
    projection
        .drawing_point_at(
            position,
            pointer.history_right,
            pointer.total,
            magnet,
            snap,
            band,
        )
        .filter(|point| point.time_ms.is_some())
}

fn shared_hover_cursor(
    pointer: &SharedPointer,
    shared_pick: Option<SharedPick>,
) -> Option<GestureCursor> {
    // The same hover cursors the mark's own pane shows.
    if !pointer.over_chrome
        && pointer
            .position
            .is_some_and(|position| pointer.area.contains(position))
        && let Some(pick) = shared_pick
    {
        // A locked mark does not take the drag, so the cursor stays the chart's.
        return match (pick.locked, pick.anchor) {
            (true, _) => None,
            (false, Some(_)) => Some(GestureCursor::Resize),
            (false, None) => Some(GestureCursor::Move),
        };
    }
    None
}
