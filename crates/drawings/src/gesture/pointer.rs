//! Pointer-tool and mirrored-mark updates belong to their retained gesture.
//! Inputs borrow coordinates and the independent store; effects return to chrome.
use super::band::{self, Band};
use super::projection::{ClickKind, DrawingProjection, PressTarget};
use super::{
    DRAWING_DRAG_THRESHOLD_PX, DrawingDrag, GestureCursor, Marks, PaneGestures, SharedDrag,
    SharedEdit, SharedInteraction, SharedPick, SharedPointer, TranslateFrom,
};
use crate::{Constrain, DrawingId, PointerHint, Px};

/// One frame of the pointer under the Pointer tool, as the window read it.
pub struct PointerFrame<'a> {
    pub bands: &'a [Band],
    // Shared marks use the prior paint's carve, not the new local input carve.
    pub cached_bands: &'a [Band],
    pub pointer: &'a SharedPointer,
    /// Whether the pointer is on the pane's own chrome (an indicator pane's
    /// chevron, header or divider), which no drawing gesture may take.
    pub on_pane_chrome: bool,
    /// A drag here is the price axis's: only a plain click is the drawings',
    /// whatever `on_pane_chrome` says, and nothing is held or moved.
    pub click_only: bool,
    /// Alt held: a click walks down the z-order.
    pub alt: bool,
    /// Shift held: a handle drag keeps its level.
    pub shift: bool,
    /// The chart reported a double click this frame.
    pub double_clicked: bool,
    pub paper_gesture: bool,
    /// Whether the armed tool is the Pointer; any other tool yields.
    pub pointer_tool: bool,
    pub shared_pick: Option<SharedPick>,
    pub shared: SharedInteraction,
    /// Whether a strategy instance is bound to this drawing, armed or not: its
    /// extent is that strategy's window, so a double click must not move it.
    pub held: &'a dyn Fn(DrawingId) -> bool,
}

#[derive(Default)]
pub struct PointerOutcome {
    pub consumed: bool,
    pub cursor: Option<GestureCursor>,
    pub begin_text_edit: bool,
    pub shared: SharedInteraction,
}
/// What releasing a press as a click did beyond selecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReleaseAnswer {
    Plain,
    /// A note was double clicked: type in it.
    TextEdit,
    /// A tool took the click; the chart must not also read it.
    ClickTaken,
    /// A tool took the double click; the chart must not also read it.
    DoubleClickTaken,
}

/// How near the last click's press a press must land for egui's time-only
/// double click to complete that click: a few pixels of hand wander.
const DOUBLE_CLICK_SLOP_PX: f32 = 6.0;

/// The last release the Pointer tool read as a click.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastClick {
    pub press: Px,
    pub drawing: Option<DrawingId>,
    /// The store's revision right after a tool took it and recorded its
    /// undo step; the double click it begins folds into that step.
    pub step: Option<u64>,
}

impl PointerOutcome {
    pub(super) fn set_cursor(&mut self, cursor: GestureCursor) {
        self.cursor = Some(cursor);
    }
}

#[derive(Clone, Copy)]
struct LocalPick<'a> {
    position: Px,
    band: Option<&'a Band>,
    history_right: f32,
    total: usize,
}

struct LocalDragFrame<'a> {
    shift: bool,
    bands: &'a [Band],
    pointer: &'a SharedPointer,
}

impl PaneGestures {
    pub fn handle_pointer_tool(
        &mut self,
        drawings: &mut Marks,
        projection: &DrawingProjection<'_>,
        frame: PointerFrame<'_>,
    ) -> PointerOutcome {
        let mut outcome = PointerOutcome {
            shared: frame.shared,
            ..Default::default()
        };
        if frame.paper_gesture || !frame.pointer_tool {
            self.yield_pointer();
            return outcome;
        }
        let pointer = frame.pointer;
        // Local picks use the current carve; shared marks use the last paint.
        let pointer_band = pointer
            .position
            .filter(|_| !pointer.over_chrome)
            .filter(|_| !frame.on_pane_chrome || frame.click_only)
            .and_then(|position| band::band_at(frame.bands, position))
            .filter(|band| band.drawable());
        let pick = pointer.position.map(|position| LocalPick {
            position,
            band: pointer_band,
            history_right: pointer.history_right,
            total: pointer.total,
        });
        let mut click_taken = false;
        let mut single_click_taken = false;
        let mut click_press = None;
        if frame.click_only && pointer.pressed {
            // Only remembered, before a release in this same frame reads it.
            self.drag_pending_from = pointer_band.and(pointer.position);
        }
        if let Some(pick) = pick {
            let (cursor, hint) = local_hover_cursor(drawings, projection, pick, frame.held);
            // Alt+click only selects: no band announces an extension.
            let hint = hint.filter(|hint| !(frame.alt && *hint == PointerHint::ExtendSide));
            // The hint's cursor replaces the move grip, never joins it; a
            // drag in flight keeps the cursor it started with.
            let cursor = match hint {
                Some(hint) if !self.drag.is_active() => Some(hint_cursor(hint)),
                _ => cursor,
            };
            if let Some(cursor) = cursor {
                outcome.set_cursor(cursor);
            }
            // Release-as-click precedes a new press.
            if pointer.released && self.drag_pending_from.is_some() {
                click_press = self.drag_pending_from;
                let answer = self.select_released_press(
                    drawings,
                    projection,
                    pick,
                    frame.alt,
                    frame.held,
                    frame.double_clicked,
                );
                outcome.begin_text_edit = answer == ReleaseAnswer::TextEdit;
                single_click_taken = answer == ReleaseAnswer::ClickTaken;
                click_taken = single_click_taken || answer == ReleaseAnswer::DoubleClickTaken;
            }
        }
        let started = pointer.pressed
            && !frame.click_only
            && pick.is_some_and(|pick| self.begin_local_drag(drawings, projection, pick));
        // Keep threshold calculation unconditional and before initiation gating.
        let past_threshold = self.past_drag_threshold(pointer.position);
        self.advance_local_drag(
            drawings,
            projection,
            LocalDragFrame {
                shift: frame.shift,
                bands: frame.bands,
                pointer,
            },
            !started && past_threshold,
            &mut outcome,
        );
        if frame.click_only && !self.shared_drag.is_active() {
            // A click takes a mirrored mark when it took none of this pane's.
            let pick = frame.shared_pick.filter(|_| drawings.selected().is_none());
            if let Some(pick) = pick.filter(|_| click_press.is_some()) {
                outcome.shared.owner = Some(pick.owner);
                outcome.shared.edit = Some(SharedEdit::Select(pick.index));
            }
        } else if !self.drag.is_active() {
            self.interact_shared(
                projection,
                frame.cached_bands,
                frame.shared_pick.filter(|_| !frame.on_pane_chrome),
                &mut outcome,
                SharedPointer {
                    position: pointer.position,
                    area: pointer.area,
                    over_chrome: pointer.over_chrome,
                    pressed: pointer.pressed,
                    down: pointer.down,
                    released: pointer.released,
                    history_right: pointer.history_right,
                    total: pointer.total,
                    magnet: pointer.magnet,
                },
            );
        }
        // Local release remains consumed even after its state is cleared.
        outcome.consumed = click_taken || self.drag.is_active() || self.shared_drag.is_active();
        if pointer.released {
            self.finish_local_release(drawings);
            // A click's undo step stays open to the double click it begins.
            self.last_click = click_press.map(|press| LastClick {
                press,
                drawing: drawings.selected_id(),
                step: single_click_taken.then(|| drawings.revision()),
            });
        }
        outcome
    }

    fn select_released_press(
        &mut self,
        drawings: &mut Marks,
        projection: &DrawingProjection<'_>,
        pick: LocalPick<'_>,
        alt: bool,
        // Which drawings a strategy holds: their extent is its window.
        held: &dyn Fn(DrawingId) -> bool,
        double_clicked: bool,
    ) -> ReleaseAnswer {
        let LocalPick {
            position,
            band: pointer_band,
            history_right,
            total,
        } = pick;
        // A plain click selects what the *press* grabbed: opening the panel
        // moves the chart under the pointer, so the release must not
        // re-decide. Alt+click re-decides, walking down the z-order from the
        // current selection, once the layout is settled.
        let selected = if alt {
            pointer_band.and_then(|band| {
                projection.drawing_below_selection(drawings, position, band, history_right, total)
            })
        } else {
            self.press_pick.take().unwrap_or_else(|| {
                // No press was recorded: ask now.
                pointer_band.and_then(|band| {
                    projection.drawing_pick_at(drawings, position, band, history_right, total)
                })
            })
        };
        drawings.select(selected);
        // A double click on a note types in it. Read here, not in the
        // free-chart branch: a click on an object clears `primary_free`.
        if double_clicked
            && let Some(index) = selected
            && drawings
                .items()
                .get(index)
                .is_some_and(|drawing| drawing.tool.holds_text() && !drawing.locked)
        {
            self.content_editing = Some(index);
            return ReleaseAnswer::TextEdit;
        }
        // Any other tool may own a click or a double click on its body. Not
        // after a handle grab, an Alt+click, or on a strategy-bound drawing.
        // The change arrives worked out: either the object changes and takes
        // the click, or nothing moves and the chart reads it.
        if alt || matches!(self.drag, DrawingDrag::Handle { .. }) {
            return ReleaseAnswer::Plain;
        }
        let Some(band) = pointer_band else {
            return ReleaseAnswer::Plain;
        };
        let target = |kind| {
            projection.click_target(
                drawings,
                selected,
                position,
                kind,
                band,
                history_right,
                total,
                held,
            )
        };
        // egui's double click is time-only: it completes the last click only
        // when its press lands near that one's, on that click's drawing.
        let repeat = self.last_click.filter(|last| {
            double_clicked
                && self
                    .drag_pending_from
                    .is_some_and(|press| press.distance(last.press) <= DOUBLE_CLICK_SLOP_PX)
        });
        let (index, payload, answer, step) =
            match repeat.map(|last| (last, target(ClickKind::Double))) {
                Some((last, Some((index, payload))))
                    if last
                        .drawing
                        .is_none_or(|id| id == drawings.items()[index].id) =>
                {
                    (index, payload, ReleaseAnswer::DoubleClickTaken, last.step)
                }
                // A double click that changes nothing leaves it to the chart.
                Some((_, None)) => return ReleaseAnswer::Plain,
                _ => match target(ClickKind::Single) {
                    Some((index, payload)) => (index, payload, ReleaseAnswer::ClickTaken, None),
                    None => return ReleaseAnswer::Plain,
                },
            };
        // A double click folds into its first click's step: one Ctrl+Z goes
        // back to before that click, never to the state between.
        if let Some(step) = step {
            drawings.fold_into_last_step(step);
        }
        // Baseline first, so the change is one undo step.
        drawings.begin_gesture();
        drawings.items_mut()[index].payload = payload;
        drawings.select(Some(index));
        answer
    }

    fn begin_local_drag(
        &mut self,
        drawings: &mut Marks,
        projection: &DrawingProjection<'_>,
        pick: LocalPick<'_>,
    ) -> bool {
        let LocalPick {
            position,
            band,
            history_right,
            total,
        } = pick;
        let Some(band) = band else {
            return false;
        };
        // Asked once, on the geometry the user saw at the press, as hover does.
        let target = projection.press_target(drawings, position, band, history_right, total);
        self.press_pick = Some(target.map(PressTarget::index));
        self.drag_pending_from = Some(position);
        self.translate_from = None;
        if let Some(PressTarget::Handle {
            index: drawing_index,
            handle,
        }) = target
        {
            drawings.select(Some(drawing_index));
            // A locked mark is selected, never held: its drag pans the chart.
            if !drawings.items()[drawing_index].locked {
                drawings.begin_gesture();
                self.drag = DrawingDrag::Handle {
                    drawing_index,
                    handle,
                };
            }
        } else if let Some(PressTarget::Body { index, .. }) = target
            && !projection.locked_fill_only(drawings, index, position, band, history_right, total)
        {
            drawings.select(Some(index));
            if !drawings.items()[index].locked {
                drawings.begin_gesture();
                self.translate_from = Some(TranslateFrom {
                    index,
                    last: position,
                    free: drawings.items()[index].points.clone(),
                });
                self.drag = DrawingDrag::Translate;
            }
        }
        // A press that hits no geometry belongs to whatever the window routed
        // it to; deselection happens through the window-routed click above.
        self.drag.is_active()
    }

    /// Whether the pointer has travelled past the drag threshold in this
    /// gesture; both moves then read the pointer's position, not a delta.
    fn past_drag_threshold(&mut self, pointer_position: Option<Px>) -> bool {
        match (self.drag_pending_from, pointer_position) {
            (Some(origin), Some(position)) => {
                let past = (position - origin).length() >= DRAWING_DRAG_THRESHOLD_PX;
                if past {
                    self.drag_pending_from = None;
                }
                past
            }
            // No pending origin: the threshold was passed earlier.
            (None, _) => true,
            (Some(_), None) => false,
        }
    }

    fn advance_local_drag(
        &mut self,
        drawings: &mut Marks,
        projection: &DrawingProjection<'_>,
        frame: LocalDragFrame<'_>,
        past_threshold: bool,
        outcome: &mut PointerOutcome,
    ) {
        if !frame.pointer.down || !past_threshold {
            return;
        }
        match self.drag {
            DrawingDrag::Handle {
                drawing_index,
                handle,
            } => move_handle(
                drawings,
                projection,
                &frame,
                (drawing_index, handle),
                outcome,
            ),
            DrawingDrag::Translate => {
                // A selection that moved off the grabbed drawing, or anchors
                // re-cut under it, ends the move: the object holds still.
                let grabbed = (self.translate_from.as_mut())
                    .filter(|from| drawings.selected() == Some(from.index));
                match grabbed {
                    Some(from) => translate_body(drawings, projection, &frame, from),
                    None => self.drag = DrawingDrag::Blocked,
                }
            }
            DrawingDrag::Blocked => outcome.set_cursor(GestureCursor::NotAllowed),
            DrawingDrag::None => {}
        }
    }

    fn finish_local_release(&mut self, drawings: &mut Marks) {
        // One gesture, one undo entry — recorded only if it moved.
        drawings.commit_gesture();
        self.drag = DrawingDrag::None;
        self.translate_from = None;
        // A press that ended in a drag leaves its answer unconsumed; it must
        // not decide the *next* click.
        self.press_pick = None;
        self.drag_pending_from = None;
    }

    fn yield_pointer(&mut self) {
        self.drag = DrawingDrag::None;
        self.translate_from = None;
        self.press_pick = None;
        self.drag_pending_from = None;
        self.last_click = None;
        self.shared_drag = SharedDrag::None;
        self.shared_drag_pending_from = None;
        self.shared_pointer_mark = None;
        self.shared_drag_magnet = false;
        self.shared_drag_snap = crate::AnchorSnap::default();
    }
}

/// The hover cursor, and the hint the object under the pointer offers, both
/// read off the press's own target (no hint on a strategy-bound drawing). Off
/// every hit-test, the hint is the one the click's fallback answers to.
fn local_hover_cursor(
    drawings: &Marks,
    projection: &DrawingProjection<'_>,
    pick: LocalPick<'_>,
    held: &dyn Fn(DrawingId) -> bool,
) -> (Option<GestureCursor>, Option<PointerHint>) {
    let LocalPick {
        position,
        band,
        history_right,
        total,
    } = pick;
    let Some(band) = band else {
        return (None, None);
    };
    let Some(target) = projection.press_target(drawings, position, band, history_right, total)
    else {
        // No object here takes a press; the cursor stays the chart's own.
        let view = (history_right, total);
        return (
            None,
            projection.missed_click_hint(drawings, position, band, view, held),
        );
    };
    let drawing = &drawings.items()[target.index()];
    // A locked mark does not take the drag, so the cursor stays the chart's.
    if drawing.locked {
        return (None, None);
    }
    match target {
        PressTarget::Handle { handle, .. } => (Some(handle_cursor(drawing, handle)), None),
        // The move grip, unless the tool's hint names another cursor.
        PressTarget::Body { hint, .. } => (
            Some(GestureCursor::Move),
            hint.filter(|_| !held(drawing.id)),
        ),
    }
}

/// The cursor that announces a hint: each hint its own.
fn hint_cursor(hint: PointerHint) -> GestureCursor {
    match hint {
        PointerHint::ExtendSide => GestureCursor::ExtendSide,
        PointerHint::ResizeSide { .. } => GestureCursor::ResizeHorizontal,
        PointerHint::ResizeLevel { .. } => GestureCursor::ResizeVertical,
    }
}

/// The cursor over, or dragging, `handle`: the plain resize unless the tool
/// names a narrower grab.
fn handle_cursor(drawing: &super::Mark, handle: usize) -> GestureCursor {
    drawing
        .tool
        .handle_hint(handle)
        .map_or(GestureCursor::Resize, hint_cursor)
}

fn move_handle(
    drawings: &mut Marks,
    projection: &DrawingProjection<'_>,
    frame: &LocalDragFrame<'_>,
    (drawing_index, handle): (usize, usize),
    outcome: &mut PointerOutcome,
) {
    let bands = frame.bands;
    let pointer_position = frame.pointer.position;
    let history_right = frame.pointer.history_right;
    let total = frame.pointer.total;
    // The grabbed object's own band, not the one under the pointer, so a CVD
    // anchor never takes a price. A magnetic mark stays on a bar's extreme;
    // the magnet is the rail's, or the object's own.
    let dragged = drawings.items().get(drawing_index).and_then(|drawing| {
        let magnet = frame.pointer.magnet || drawing.own_magnet();
        Some((
            band::band_of(bands, drawing)?,
            drawing.tool.anchor_snap(),
            magnet,
        ))
    });
    if let Some((band, handle_snap, magnet)) = dragged
        && let Some(pointer) = pointer_position
    {
        let y = pointer.y.clamp(band.rect.top(), band.rect.bottom());
        // An extent no anchor holds is bounded by the band alone.
        let reshaped = projection.drag_drawing_payload_handle(
            drawings,
            drawing_index,
            handle,
            Px::new(pointer.x.clamp(band.rect.left(), band.rect.right()), y),
            band,
            (history_right, total),
        );
        // `history_right` is the last frame's and can sit left of the band.
        let position = Px::new(pointer.x.min(history_right).max(band.rect.left()), y);
        if !reshaped
            && let Some(point) = projection.drawing_point_at(
                position,
                history_right,
                total,
                magnet,
                handle_snap,
                band,
            )
        {
            projection.drag_drawing_handle(
                drawings,
                drawing_index,
                handle,
                point,
                band,
                history_right,
                total,
                if frame.shift {
                    Constrain::Level
                } else {
                    Constrain::Free
                },
            );
        }
        let cursor = drawings
            .items()
            .get(drawing_index)
            .map_or(GestureCursor::Resize, |drawing| {
                handle_cursor(drawing, handle)
            });
        outcome.set_cursor(cursor);
    }
}

/// Move the grabbed drawing by this frame's travel of the hand, then land its
/// anchors as placing would: the tool's snap, or the magnet onto the print.
fn translate_body(
    drawings: &mut Marks,
    projection: &DrawingProjection<'_>,
    frame: &LocalDragFrame<'_>,
    from: &mut TranslateFrom,
) {
    let pointer = frame.pointer;
    let Some(position) = pointer.position else {
        return;
    };
    let index = from.index;
    let dragged = drawings.items().get(index).and_then(|drawing| {
        let magnet = pointer.magnet || drawing.own_magnet();
        Some((drawing.tool, magnet, band::band_of(frame.bands, drawing)?))
    });
    if let Some((tool, magnet, band)) = dragged
        && let Some(scale) = band.scale
    {
        let (right, total) = (pointer.history_right, pointer.total);
        // Both ends read under this frame's axes, per band, inverted or not.
        let bar_at = |x| projection.viewport.bar_at_x(x, right, total);
        let delta_bar = bar_at(position.x) - bar_at(from.last.x);
        let delta_value = scale.price_at(position.y) - scale.price_at(from.last.y);
        from.last = position;
        for point in &mut from.free {
            point.bar += delta_bar;
            point.price += delta_value;
            projection.series.stamp(point);
        }
        let mut moved = from.free.clone();
        match tool.anchor_snap() {
            // A free mark keeps the hand's travel, like any unsnapped body.
            snap if snap.is_bar_extreme() && !magnet => {}
            snap if snap.takes_magnet() && !snap.is_bar_extreme() => {
                if magnet {
                    projection.snap_body(
                        &mut moved,
                        tool.body_snap(),
                        band,
                        position,
                        (right, total),
                    );
                }
            }
            snap => {
                for point in &mut moved {
                    let at = projection.drawing_screen_point(*point, right, total, &scale);
                    if let Some(snapped) =
                        projection.drawing_point_at(at, right, total, magnet, snap, band)
                    {
                        *point = snapped;
                    }
                }
            }
        }
        drawings.set_points(index, &moved);
        // Retime the anchors' market time so shared twins follow.
        projection.retime_selected(drawings);
    }
}

#[cfg(test)]
#[path = "pointer_tests.rs"]
mod pointer_tests;
