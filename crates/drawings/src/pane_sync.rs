//! A pane's drawings kept in step with its market's store.
//!
//! Charts with one market/workspace/layout key share its all-timeframes marks;
//! a chart takes another's write and keeps its own ([`Drawings::replace_shared`]).
//! Ids stay above the market's. Writes go against the pane's base, so a pane
//! that fell behind writes only what it changed ([`PaneMarks::follow_write`]).
//! Known limitation: shared marks paint under chart-only marks.
use crate::{Drawing, DrawingId, DrawingTool, Drawings, SavedDrawingExt, UndoEntry};
use quantick_workspace::layout_document::SavedDrawing;
use quantick_workspace::market_settings::{DrawingKey, MarketSettings, PaneWrite};
use quantick_workspace::market_settings_store::MarketSettingsStore;
use quantick_workspace::pane_layout::PaneLayout;
use quantick_workspace::session::LayoutSession;

#[cfg(test)]
#[path = "pane_sync_tests.rs"]
pub(crate) mod pane_sync_tests;

impl<T: Clone + PartialEq> Drawings<T> {
    /// Never hand out an id at or below `floor`: the highest id the market's
    /// store holds, so a new mark cannot collide with another chart's.
    pub fn reserve_ids(&mut self, floor: u64) {
        self.next_id = self.next_id.max(floor);
    }

    /// Put `shared` (the market's all-timeframes marks) in place of this
    /// store's copy, keeping chart-only marks, the selection and the history.
    /// Each step keeps this chart's changes laid over the new set (`rebase`);
    /// steps that change nothing are dropped. A chart-only or history-only mark
    /// whose id the set uses gets a fresh id; nothing else is renumbered.
    pub fn replace_shared(&mut self, shared: Vec<Drawing<T>>) {
        let set: Vec<DrawingId> = shared.iter().map(|drawing| drawing.id).collect();
        self.reserve_ids(set.iter().map(|id| id.0).max().unwrap_or(0));
        let renamed = self.clashes_with(&set);
        let fresh = |id: DrawingId| {
            renamed
                .iter()
                .find(|(old, _)| *old == id)
                .map(|pair| pair.1)
        };
        let steps = self.undo.iter_mut().chain(self.redo.iter_mut());
        let marks = steps.flat_map(|entry| entry.items.iter_mut());
        for drawing in marks.chain(self.items.iter_mut()) {
            drawing.id = fresh(drawing.id).unwrap_or(drawing.id);
        }
        let held: Vec<Drawing<T>> = self
            .items
            .iter()
            .filter(|drawing| drawing.all_timeframes())
            .cloned()
            .collect();
        let rewrite = |items: &[Drawing<T>]| -> Vec<Drawing<T>> {
            let then: Vec<&Drawing<T>> = items.iter().filter(|d| d.all_timeframes()).collect();
            let mut next = rebase(&shared, &held, &then);
            let own = items.iter().filter(|drawing| !drawing.all_timeframes());
            next.extend(own.cloned());
            next
        };
        self.items = rewrite(&self.items);
        for entry in self.undo.iter_mut().chain(self.redo.iter_mut()) {
            entry.items = rewrite(&entry.items);
        }
        let now = self.snapshot();
        drop_still_steps(&mut self.undo, &now);
        drop_still_steps(&mut self.redo, &now);
        self.revision += 1;
        let selected = self.selected_id().map(|id| {
            let moved = renamed.iter().find(|(old, _)| *old == id);
            moved.map_or(id, |(_, fresh)| *fresh)
        });
        let index = selected.and_then(|id| self.index_of(id));
        self.select(index);
    }

    /// Ids in `set` this chart uses for another mark, each with a fresh id.
    fn clashes_with(&mut self, set: &[DrawingId]) -> Vec<(DrawingId, DrawingId)> {
        let live: Vec<DrawingId> = self.items.iter().map(|drawing| drawing.id).collect();
        let chart_only = self
            .items
            .iter()
            .filter(|drawing| !drawing.all_timeframes());
        let steps = self.undo.iter().chain(self.redo.iter());
        let gone = steps
            .flat_map(|entry| entry.items.iter())
            .filter(|drawing| !live.contains(&drawing.id));
        let mut clashing: Vec<DrawingId> = Vec::new();
        for drawing in chart_only.chain(gone) {
            if set.contains(&drawing.id) && !clashing.contains(&drawing.id) {
                clashing.push(drawing.id);
            }
        }
        clashing
            .into_iter()
            .map(|id| (id, self.alloc_id()))
            .collect()
    }
}

/// `set` with one history step's (`then`) differences from `held` laid over it
/// by id: a mark the step lacks is taken out, one it holds differently or alone
/// is put in, an untouched one stays as `set` has it.
fn rebase<T: Clone + PartialEq>(
    set: &[Drawing<T>],
    held: &[Drawing<T>],
    then: &[&Drawing<T>],
) -> Vec<Drawing<T>> {
    let mut next = set.to_vec();
    for gone in held
        .iter()
        .filter(|now| !then.iter().any(|old| old.id == now.id))
    {
        next.retain(|drawing| drawing.id != gone.id);
    }
    for &old in then {
        if held.iter().any(|now| now.id == old.id && now == old) {
            continue;
        }
        match next.iter_mut().find(|drawing| drawing.id == old.id) {
            Some(slot) => {
                let identity = slot.durable_identity.clone();
                *slot = old.clone();
                if identity.is_some() {
                    slot.durable_identity = identity;
                }
            }
            None => next.push(old.clone()),
        }
    }
    next
}

/// Drop the steps of `stack` (oldest first) equal to the state above them.
fn drop_still_steps<T: PartialEq>(stack: &mut Vec<UndoEntry<T>>, now: &UndoEntry<T>) {
    let mut index = stack.len();
    while index > 0 {
        index -= 1;
        let above = stack.get(index + 1).unwrap_or(now);
        if stack[index] == *above {
            stack.remove(index);
        }
    }
}

/// The all-timeframes marks a pane holds, as its next write's base: read
/// before the pane dresses them in its ground's ink.
fn shared_base(drawings: &Drawings<DrawingTool>) -> Vec<SavedDrawing> {
    let shared = drawings
        .items()
        .iter()
        .filter(|drawing| drawing.all_timeframes());
    shared.map(SavedDrawing::from_drawing).collect()
}

/// Fill an emptied pane holding `key`, cut at `bars`, with what it shows, and
/// record what it loaded of the market's set in `base`.
pub fn adopt_pane(
    drawings: &mut Drawings<DrawingTool>,
    base: &mut Vec<SavedDrawing>,
    settings: &MarketSettings,
    key: &DrawingKey,
    bars: &str,
) {
    drawings.reserve_ids(settings.max_drawing_id(&key.market));
    drawings.reserve_names(&key.market, &settings.name_floors(&key.market));
    drawings.adopt(crate::pane_marks(settings, key, bars));
    *base = shared_base(drawings);
    // The file's look is the base; this pane wears its own ground's ink.
    drawings.wear_ground();
}

/// Bring a pane's copy of its market's all-timeframes marks up to the store
/// ([`Drawings::replace_shared`]). The caller re-anchors the pane after.
pub fn refresh_shared(
    drawings: &mut Drawings<DrawingTool>,
    base: &mut Vec<SavedDrawing>,
    settings: &MarketSettings,
    key: &DrawingKey,
    _bars: &str,
) {
    drawings.reserve_ids(settings.max_drawing_id(&key.market));
    drawings.reserve_names(&key.market, &settings.name_floors(&key.market));
    let shared = crate::saved::live(&settings.shared_drawings(key), key);
    drawings.replace_shared(shared);
    *base = shared_base(drawings);
    drawings.wear_ground();
}

/// Write what a pane holding `key`, cut at `bars`, holds, against what it last
/// loaded. A pane that was behind the store is brought up to it
/// ([`PaneWrite::merged`]); the caller re-anchors it then.
pub fn persist_pane(
    drawings: &mut Drawings<DrawingTool>,
    base: &mut Vec<SavedDrawing>,
    settings: &mut MarketSettings,
    key: &DrawingKey,
    bars: &str,
) -> PaneWrite {
    let (write, written) = crate::saved::write_marks(settings, key, bars, drawings.items(), base);
    keep_name_floors(drawings, settings, key);
    if write.merged {
        refresh_shared(drawings, base, settings, key, bars);
    } else {
        // What was written, never this pane's ground ink: see `store_marks`.
        *base = written;
    }
    drawings.reserve_ids(settings.max_drawing_id(&key.market));
    drawings.reserve_names(&key.market, &settings.name_floors(&key.market));
    write
}

/// How a pane takes its marks from the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneSync {
    /// An emptied pane fills: see [`adopt_pane`].
    Adopt,
    /// A pane drops what it holds and takes it again, its selection kept by id.
    Readopt,
    /// Only the market's all-timeframes marks: see [`refresh_shared`].
    Refresh,
}

/// Bring a pane holding `key`, cut at `bars`, to the store, the `sync` way.
pub fn sync_pane(
    sync: PaneSync,
    drawings: &mut Drawings<DrawingTool>,
    base: &mut Vec<SavedDrawing>,
    settings: &MarketSettings,
    key: &DrawingKey,
    bars: &str,
) {
    match sync {
        PaneSync::Adopt => adopt_pane(drawings, base, settings, key, bars),
        PaneSync::Readopt => {
            let selected = drawings.selected_id();
            drawings.take_all();
            adopt_pane(drawings, base, settings, key, bars);
            let index = selected.and_then(|id| drawings.index_of(id));
            drawings.select(index);
        }
        PaneSync::Refresh => refresh_shared(drawings, base, settings, key, bars),
    }
}

/// Empty a pane holding `key`, cut at `bars`, into the store.
pub fn put_away_pane(
    drawings: &mut Drawings<DrawingTool>,
    base: &mut Vec<SavedDrawing>,
    settings: &mut MarketSettings,
    key: &DrawingKey,
    bars: &str,
) -> PaneWrite {
    keep_name_floors(drawings, settings, key);
    let marks = drawings.take_all();
    crate::store_marks(settings, key, bars, &marks, &std::mem::take(base))
}

/// Write the names the pane handed out into the market's high-water, so a
/// deleted mark's name is not reused after a restart.
fn keep_name_floors(
    drawings: &Drawings<DrawingTool>,
    settings: &mut MarketSettings,
    key: &DrawingKey,
) {
    if let Some(floors) = drawings.name_floors_of(&key.market) {
        settings.raise_name_floors(&key.market, floors);
    }
}

/// One pane's side of the store: its marks, its layout bookkeeping, the bars
/// it is cut to now and how its host writes a bar rule.
pub struct PaneMarks<'a, B> {
    pub drawings: &'a mut Drawings<DrawingTool>,
    pub layout: &'a mut PaneLayout<B>,
    pub now: B,
    pub rule: fn(B) -> String,
}

impl<B: Copy + PartialEq> PaneMarks<'_, B> {
    /// The bars the pane's marks were brought out at, and are written back at.
    fn bars(&self) -> String {
        (self.rule)(self.layout.drawings_spec.unwrap_or(self.now))
    }

    /// Empty the pane into the store under the key it holds. A pane never
    /// loaded drops what a hook or a test placed before seeding, with the key.
    pub fn put_away(self, settings: &mut MarketSettings) -> PaneWrite {
        let bars = self.bars();
        self.layout.drawings_spec = None;
        self.layout.recut_checked = None;
        self.layout.behind = PaneWrite::default();
        let Some(key) = self.layout.drawings_key.take() else {
            self.drawings.take_all();
            return PaneWrite::default();
        };
        let base = &mut self.layout.shared_base;
        let write = put_away_pane(self.drawings, base, settings, &key, &bars);
        self.layout.saved_revision = self.drawings.revision();
        write
    }

    /// Take what `key` shows at the pane's held bars, the `sync` way.
    pub fn sync(self, sync: PaneSync, settings: &MarketSettings, key: &DrawingKey) {
        let bars = self.bars();
        self.layout.behind = PaneWrite::default();
        sync_pane(
            sync,
            self.drawings,
            &mut self.layout.shared_base,
            settings,
            key,
            &bars,
        );
    }

    /// Write the pane's marks back; `None` for a pane that holds no key.
    pub fn persist(self, settings: &mut MarketSettings) -> Option<(DrawingKey, PaneWrite)> {
        let key = self.layout.drawings_key.clone()?;
        let bars = self.bars();
        let base = &mut self.layout.shared_base;
        let write = persist_pane(self.drawings, base, settings, &key, &bars);
        self.layout.saved_revision = self.drawings.revision();
        // Written against its base, it is level with the store now.
        self.layout.behind = PaneWrite::default();
        Some((key, write))
    }

    /// Whether the pane takes a write now, and how: `write` names the writer's
    /// key and what it changed, `None` asks after one it waited out. A busy or
    /// dirty pane takes nothing and is marked behind ([`PaneLayout::behind`]).
    /// The caller syncs the answer and re-anchors.
    #[must_use]
    pub fn follow_write(
        self,
        write: Option<(&DrawingKey, PaneWrite)>,
        busy: bool,
    ) -> Option<(DrawingKey, PaneSync)> {
        let key = self.layout.drawings_key.clone()?;
        if let Some((writer, write)) = write.filter(|(writer, write)| write.reaches(writer, &key)) {
            self.layout.behind.all_timeframes |= write.all_timeframes;
            self.layout.behind.own |= write.own && *writer == key;
        }
        let behind = self.layout.behind;
        let dirty = self.layout.drawings_dirty(self.drawings.revision());
        if !behind.changed() || busy || dirty {
            return None;
        }
        let sync = if behind.own {
            PaneSync::Readopt
        } else {
            PaneSync::Refresh
        };
        Some((key, sync))
    }

    /// Each frame before a write: tell the marks the pane's strip layout and
    /// the book's layouts, keep ids above the market's, and let a quiet re-cut
    /// move only bars (`PaneLayout::recut_in_place`).
    pub fn follow_store(self, store: &MarketSettingsStore, session: &LayoutSession) {
        let layout = self
            .layout
            .drawings_key
            .as_ref()
            .and_then(|key| key.scope)
            .map_or_else(
                || session.strip_layout_of(self.layout.layout_id()),
                |scope| scope.layout,
            );
        self.drawings.set_layout(Some(layout));
        let live = session.book().layouts().iter().map(|layout| layout.id);
        self.drawings.set_live_layouts(live);
        let settings = store.settings();
        if let Some(key) = &self.layout.drawings_key {
            self.drawings
                .reserve_ids(settings.max_drawing_id(&key.market));
            self.drawings
                .reserve_names(&key.market, &settings.name_floors(&key.market));
        }
        let rule = self.rule;
        self.layout
            .recut_in_place(self.now, store.revision(), |key, held, now| {
                settings.same_marks_at(key, &rule(*held), &rule(*now))
            });
    }
}
