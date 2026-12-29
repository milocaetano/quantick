//! The drawings collection itself: what it holds, what is selected, what is
//! hidden or locked, and the undo history behind every change.

use crate::{
    DeleteOutcome, Drawing, DrawingId, Drawings, PlacementBatch, UNDO_HISTORY_LIMIT, UndoEntry,
};
use quantick_workspace::drawing_identity::DurableDrawingRef;
// Named only by the test-side authorship setter below.
#[cfg(any(test, feature = "test-support"))]
use crate::DrawingAuthor;

impl<T: Clone + PartialEq> Drawings<T> {
    /// Stable identity, constant-time even when read once per painted object.
    #[must_use]
    pub fn selected_id(&self) -> Option<DrawingId> {
        self.selection.get()
    }

    /// Share the authoritative selection with the pane interaction owner.
    pub fn selection_handle(&self) -> quantick_chart_interaction::pane::Selection {
        self.selection.clone()
    }

    /// Change counter: equal readings mean nothing to write.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision + self.note_display.revision()
    }

    /// Empty the store and hand back what it held. Undo history goes too, so no
    /// undo brings back another market's mark. Ids are not rewound.
    pub fn take_all(&mut self) -> Vec<Drawing<T>> {
        self.revision += 1;
        self.draft = None;
        self.selection.set(None);
        self.undo.clear();
        self.redo.clear();
        self.gesture_baseline = None;
        std::mem::take(&mut self.items)
    }

    /// Fill an emptied store from saved objects. A free id is kept (the counter
    /// moves past it); id `0` or a taken id gets a fresh one. Anchors keep their
    /// bar offsets until the pane re-anchors them.
    pub fn adopt(&mut self, items: impl IntoIterator<Item = Drawing<T>>) {
        self.revision += 1;
        for mut drawing in items {
            let wanted = drawing.id.0;
            let taken = self.items.iter().any(|held| held.id.0 == wanted);
            if wanted == 0 || taken {
                drawing.id = self.alloc_id();
            } else {
                self.next_id = self.next_id.max(wanted);
            }
            self.items.push(drawing);
        }
    }

    #[must_use]
    pub fn items(&self) -> &[Drawing<T>] {
        &self.items
    }

    /// Mutable access for **derived-state refresh only** (`frvp::refresh`).
    /// Nothing reached through here may take part in payload equality, or a
    /// refresh would register as an undo step; see `FrvpPayload::eq`.
    #[must_use]
    pub fn items_mut(&mut self) -> &mut [Drawing<T>] {
        &mut self.items
    }

    /// The in-flight draft, under [`Self::items_mut`]'s contract.
    #[must_use]
    pub fn draft_mut(&mut self) -> Option<&mut Drawing<T>> {
        self.draft.as_mut()
    }

    /// How many shown objects the tab's other panes also paint.
    #[must_use]
    pub fn shared_count(&self) -> usize {
        self.shown().filter(|(_, item)| item.shared()).count()
    }

    pub(crate) fn alloc_id(&mut self) -> DrawingId {
        self.next_id += 1;
        DrawingId(self.next_id)
    }

    /// Current index of `id`, good only until the next reorder or delete.
    #[must_use]
    pub fn index_of(&self, id: DrawingId) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.selection.get().and_then(|id| self.index_of(id))
    }

    /// Select the object at `index`, or nothing if this chart does not show it.
    pub fn select(&mut self, selected: Option<usize>) {
        self.let_go = None;
        self.selection.set(
            selected
                .filter(|&index| self.in_layout(index))
                .and_then(|index| self.items.get(index))
                .map(|drawing| drawing.id),
        );
    }

    #[must_use]
    pub fn selected_mut(&mut self) -> Option<&mut Drawing<T>> {
        self.selected().and_then(|index| self.items.get_mut(index))
    }

    #[must_use]
    pub fn draft(&self) -> Option<&Drawing<T>> {
        self.draft.as_ref()
    }

    #[must_use]
    pub fn draft_len(&self) -> usize {
        self.draft.as_ref().map_or(0, |draft| draft.points.len())
    }

    #[must_use]
    pub fn all_hidden(&self) -> bool {
        self.all_hidden
    }

    /// Whether the object at `index` paints and hit-tests this frame.
    #[must_use]
    pub fn is_visible(&self, index: usize) -> bool {
        !self.all_hidden
            && self.in_layout(index)
            && self.items.get(index).is_some_and(|item| !item.hidden)
    }

    pub(crate) fn snapshot(&self) -> UndoEntry<T> {
        UndoEntry {
            items: self.items.clone(),
            all_hidden: self.all_hidden,
            seq: 0,
        }
    }

    /// Push `before` as one undo step if the store actually changed since.
    pub(crate) fn record(&mut self, mut before: UndoEntry<T>) {
        // Showing a legacy note during an open gesture is not an undo step.
        if self.note_display.revision() > 0 {
            for (then, now) in before.items.iter_mut().zip(&self.items) {
                if then.id == now.id {
                    then.retain_legacy_text_zoom(now);
                }
            }
        }
        for now in &mut self.items {
            if let Some(then) = before.items.iter().find(|then| then.id == now.id) {
                now.own_look_edit(then);
            }
        }
        if before == self.snapshot() {
            return;
        }
        self.revision += 1;
        before.seq = crate::store::next_history_seq();
        self.undo.push(before);
        if self.undo.len() > UNDO_HISTORY_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.settle_selection();
    }

    /// Whether a coalescing gesture is open on this store. The layout store
    /// asks it: a drag in flight is not a change to write yet.
    #[must_use]
    pub fn in_gesture(&self) -> bool {
        self.gesture_baseline.is_some()
    }

    /// Whether changing the pane's layout would interrupt a drawing edit.
    /// The shell supplies only the native drag state; drafts and gestures live here.
    #[must_use]
    pub fn layout_facts(&self, dragging: bool) -> quantick_workspace::session::PaneFacts {
        quantick_workspace::session::PaneFacts {
            gesture_in_flight: self.in_gesture() || self.draft().is_some() || dragging,
        }
    }

    /// Start coalescing: the next [`Self::commit_gesture`] records everything
    /// mutated in between as a single undo entry. Idempotent within a gesture.
    pub fn begin_gesture(&mut self) {
        if self.gesture_baseline.is_none() {
            self.gesture_baseline = Some(self.snapshot());
        }
    }

    /// Reopen the last undo step as the open gesture's baseline, so one Ctrl+Z
    /// undoes both. Only while nothing was recorded or undone since
    /// `revision`, read right after that step.
    pub fn fold_into_last_step(&mut self, revision: u64) {
        if revision == self.revision()
            && let Some(step) = self.undo.pop()
        {
            self.gesture_baseline = Some(step);
        }
    }

    /// End coalescing. A gesture that changed nothing records nothing.
    pub fn commit_gesture(&mut self) {
        if let Some(baseline) = self.gesture_baseline.take() {
            self.record(baseline);
        }
    }

    /// Record an already-applied edit to one object, given its pre-edit state
    /// (the inspector's coalesced slider/color gestures). A new pick of where
    /// it shows is made on this chart's layout (`Self::claim_for_layout`).
    pub fn record_edit_of(&mut self, index: usize, before_drawing: Drawing<T>) {
        let mut before = self.snapshot();
        let Some(slot) = before.items.get_mut(index) else {
            return;
        };
        self.claim_for_layout(index, &before_drawing);
        self.items[index].bind_resized_text(&before_drawing, self.text_spacing);
        *slot = before_drawing;
        self.record(before);
    }

    /// Install the inspector's edited copy now, even while its undo step is open.
    pub fn replace_edited(&mut self, index: usize, mut edited: Drawing<T>) {
        if let Some(drawing) = self.items.get_mut(index) {
            edited.retain_legacy_text_zoom(drawing);
            edited.own_look_edit(drawing);
            edited.bind_resized_text(drawing, self.text_spacing);
            *drawing = edited;
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub(crate) fn restore(&mut self, mut entry: UndoEntry<T>) {
        // Metadata issued after an external inspector snapshot must survive
        // that snapshot's later commit/undo. Runtime IDs are never reused.
        for drawing in &mut entry.items {
            if let Some(held) = self.items.iter().find(|held| held.id == drawing.id) {
                if let Some(identity) = &held.durable_identity {
                    drawing.durable_identity = Some(identity.clone());
                }
                drawing.retain_legacy_text_zoom(held);
            }
        }
        self.revision += 1;
        self.items = entry.items;
        self.all_hidden = entry.all_hidden;
        self.draft = None;
        self.settle_selection();
    }

    fn stamped_snapshot(&self) -> UndoEntry<T> {
        UndoEntry {
            seq: crate::store::next_history_seq(),
            ..self.snapshot()
        }
    }

    /// When the step [`Self::undo`] would take joined the history; across
    /// panes the larger is the newer. `None` with nothing to undo.
    #[must_use]
    pub fn last_undo_seq(&self) -> Option<u64> {
        self.undo.last().map(|entry| entry.seq)
    }

    /// [`Self::last_undo_seq`] for [`Self::redo`].
    #[must_use]
    pub fn last_redo_seq(&self) -> Option<u64> {
        self.redo.last().map(|entry| entry.seq)
    }

    pub fn undo(&mut self) -> bool {
        let Some(entry) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.stamped_snapshot());
        self.restore(entry);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(entry) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.stamped_snapshot());
        self.restore(entry);
        true
    }

    /// [`Self::record`] for a delete: the alert targets `before` held and the
    /// store no longer does are kept for the host.
    fn record_delete(&mut self, before: UndoEntry<T>) {
        let gone = (before.items.iter())
            .filter(|old| self.index_of(old.id).is_none())
            .filter_map(|old| old.durable_identity.clone());
        let gone: Vec<_> = gone.collect();
        self.deleted_targets.extend(gone);
        self.record(before);
    }

    /// The alert targets explicit deletes removed since the last call. Only
    /// the delete commands add to it: emptying, restoring, syncing and undo
    /// do not.
    pub fn take_deleted_targets(&mut self) -> Vec<DurableDrawingRef> {
        std::mem::take(&mut self.deleted_targets)
    }

    /// Remove every drawing this chart owns ([`Self::owns`]), locked ones too,
    /// as one undo step; returns how many went.
    pub fn delete_all(&mut self) -> usize {
        if self.owned_count() == 0 {
            return 0;
        }
        let before = self.snapshot();
        let count = self.remove_owned();
        self.selection.set(None);
        self.record_delete(before);
        count
    }

    /// One delete command for every trigger. A locked object needs `force`; a
    /// mark this chart does not show is never deleted.
    pub fn delete_selected(&mut self, force: bool) -> DeleteOutcome {
        let Some(index) = self.selected().filter(|&index| self.in_layout(index)) else {
            return DeleteOutcome::NothingSelected;
        };
        if self.items[index].locked && !force {
            return DeleteOutcome::NeedsConfirmation;
        }
        let before = self.snapshot();
        self.items.remove(index);
        self.selection.set(None);
        self.record_delete(before);
        DeleteOutcome::Deleted
    }

    pub fn set_selected_locked(&mut self, locked: bool) {
        if let Some(index) = self.selected() {
            self.set_locked_at(index, locked);
        }
    }

    pub fn set_selected_hidden(&mut self, hidden: bool) {
        if let Some(index) = self.selected() {
            self.set_hidden_at(index, hidden);
        }
    }

    /// Remove one object by identity, wherever it sits, selected or locked or not.
    pub fn remove_by_id(&mut self, id: DrawingId) -> bool {
        let Some(index) = self.items.iter().position(|drawing| drawing.id == id) else {
            return false;
        };
        let before = self.snapshot();
        self.items.remove(index);
        self.selection
            .set(self.selection.get().filter(|held| *held != id));
        self.record_delete(before);
        true
    }

    /// Open a call that places several objects. The history is set aside,
    /// so the steps each placement records cannot clear redo or push the
    /// oldest step past [`UNDO_HISTORY_LIMIT`].
    pub fn begin_placements(&mut self) -> PlacementBatch<T> {
        PlacementBatch {
            baseline: self.snapshot(),
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            selected: self.selected(),
        }
    }

    /// The call succeeded: its placements fold into one undo step.
    pub fn commit_placements(&mut self, batch: PlacementBatch<T>) {
        self.undo = batch.undo;
        self.redo = batch.redo;
        self.record(batch.baseline);
    }

    /// The call failed part-way: everything returns to where the call began.
    pub fn retract_placements(&mut self, batch: PlacementBatch<T>) {
        self.undo = batch.undo;
        self.redo = batch.redo;
        self.restore(batch.baseline);
        self.select(batch.selected);
    }

    /// Remove every operator-placed object as one undo step; returns how many.
    pub fn remove_authored(&mut self) -> usize {
        if !self.items.iter().any(|drawing| drawing.author.is_some()) {
            return 0;
        }
        let before = self.snapshot();
        let previous = self.items.len();
        self.items.retain(|drawing| drawing.author.is_none());
        self.record_delete(before);
        previous - self.items.len()
    }

    /// How many held objects (any layout) an operator other than the trader placed.
    #[must_use]
    pub fn authored_count(&self) -> usize {
        self.items
            .iter()
            .filter(|drawing| drawing.author.is_some())
            .count()
    }

    /// Set who placed one object after the fact, so tests need no gateway.
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_author_at(&mut self, index: usize, author: Option<DrawingAuthor>) {
        if let Some(drawing) = self.items.get_mut(index) {
            drawing.author = author;
        }
    }

    pub fn set_locked_at(&mut self, index: usize, locked: bool) {
        let before = self.snapshot();
        if let Some(drawing) = self.items.get_mut(index) {
            drawing.locked = locked;
            self.record(before);
        }
    }

    /// Set one object's own magnet as one undo step; answers whether it moved.
    pub fn set_magnet_at(&mut self, index: usize, magnet: bool) -> bool {
        if self
            .items
            .get(index)
            .is_none_or(|drawing| drawing.magnet == magnet)
        {
            return false;
        }
        let before = self.snapshot();
        self.items[index].magnet = magnet;
        self.record(before);
        true
    }

    pub fn set_hidden_at(&mut self, index: usize, hidden: bool) {
        let before = self.snapshot();
        if let Some(drawing) = self.items.get_mut(index) {
            drawing.hidden = hidden;
            self.record(before);
        }
    }

    /// Z-order: painting walks the list front-to-back, hit-testing walks it
    /// back-to-front, so the last item is the topmost object.
    pub fn bring_to_front(&mut self, index: usize) {
        if index >= self.items.len() || index + 1 == self.items.len() {
            return;
        }
        let before = self.snapshot();
        let drawing = self.items.remove(index);
        self.items.push(drawing);
        // The headless selection holds the stable object id across reorders.
        self.record(before);
    }

    /// The *opening* hidden state, seeded as a pane is built. Not
    /// [`Self::set_all_hidden`], which records an undo step: a new pane's
    /// first Ctrl+Z would un-hide drawings instead of doing nothing.
    pub fn open_all_hidden(&mut self, hidden: bool) {
        self.all_hidden = hidden;
    }

    pub fn set_all_hidden(&mut self, hidden: bool) {
        let before = self.snapshot();
        self.all_hidden = hidden;
        self.record(before);
    }

    /// Whether every owned drawing is locked; an empty collection is not.
    #[must_use]
    pub fn all_locked(&self) -> bool {
        let mut owned = self.items.iter().filter(|item| self.owns(item)).peekable();
        owned.peek().is_some() && owned.all(|item| item.locked)
    }

    /// Lock or unlock every drawing this chart owns ([`Self::owns`]) as one undo step.
    pub fn set_all_locked(&mut self, locked: bool) {
        let before = self.snapshot();
        for item in self.owned_mut() {
            item.locked = locked;
        }
        self.record(before);
    }
}

impl Drawings<crate::DrawingTool> {
    /// Switch the drawing `id`'s own magnet as one undo step; answers whether
    /// it moved. Refused with `None` for an id this chart does not show, and
    /// with the tool's `(name, id)` when asked on for a tool that snaps by its
    /// own rule. Off is always reachable, so a stale flag can be cleared.
    pub fn set_own_magnet(
        &mut self,
        id: DrawingId,
        enabled: bool,
    ) -> Result<bool, Option<(&'static str, &'static str)>> {
        let index = self.shown_index_of(id).ok_or(None)?;
        let tool = self.items[index].tool;
        if enabled && !self.items[index].takes_magnet() {
            return Err(Some((tool.name(), tool.id())));
        }
        Ok(self.set_magnet_at(index, enabled))
    }
}
