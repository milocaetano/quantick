//! The layout operations every pane is kept equal to its layout by: a pane
//! that just appeared seeded, a pane switched, a layout created, renamed or
//! deleted, the tabs moved onto their workspace's copies, and the labels the
//! pane headers show.
//!
//! Contract: the host implements [`LayoutPanes`] once over the panes it holds
//! and lends it as [`LayoutOps`]. The order the session, the pane's binding,
//! its indicators, its drawings and the save clock change in is decided here
//! over `quantick_workspace::session`'s plans; the host owns the panes, their
//! workers, the drawing desk and the clock, and tells the time (`now`), which
//! stamps the layout store's change.
//!
//! It also promotes a selected drawing to a durable alert target
//! ([`resolve_alert_target`]): the refusals, the identity proposal and the
//! order the pane, its marks and the workspace book commit in.
//!
//! **A layout per pane.** The workspace holds one book of layouts, and each
//! pane shows one of them (its `PaneLayout`). Two panes side by side
//! may show two — a CVD on the flow chart, a lone average on the context
//! chart — or the same one, in which case they are two readings of one set
//! and are kept equal. The strip and the number keys switch the *focused*
//! pane; a pane that opens takes the focused pane's layout. The book's
//! `active` is the trader's last pick, and the default for a pane that has
//! none.

use quantick_chart_interaction::pane::PaneSide;
use quantick_control_wire::alerts::{DrawingSelector, TargetResolveError};
use quantick_drawings::{DrawingId, DrawingTool, Drawings};
use quantick_session::prompt::Prompt;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_workspace::drawing_identity::DurableDrawingRef;
use quantick_workspace::indicator_document::SavedIndicator;
use quantick_workspace::layout_document::{LayoutError, LayoutId};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::DrawingKey;
use quantick_workspace::pane_layout::PaneLayout;
use quantick_workspace::session::{LayoutEffect, PaneFacts, Selection};
use quantick_workspace::workspace_recipe::WorkspaceRecipe;
use std::time::Instant;

#[cfg(test)]
#[path = "layout_ops_tests.rs"]
mod layout_ops_tests;

pub use quantick_drawings::desk::PaneAt;

/// What the layout operations read off one pane.
pub struct LayoutPaneRead<'a, Bars> {
    /// The pane's stable id.
    pub id: u64,
    pub layout: &'a PaneLayout<Bars>,
    pub facts: PaneFacts,
    pub drawings: &'a Drawings<DrawingTool>,
}

/// The panes of the bound workspace and the layout store, as the layout
/// operations reach them. The host owns the panes, their indicator workers
/// and the drawing desk.
pub trait LayoutPanes {
    /// The host's bar rule, carried by [`PaneLayout`] and never read here.
    type Bars;
    fn layout_store(&self) -> &LayoutStore;
    fn layout_store_mut(&mut self) -> &mut LayoutStore;
    /// Every pane there is, tab by tab, flow first per tab.
    fn layout_targets(&self) -> impl Iterator<Item = PaneAt> + '_;
    /// One built pane, or `None` when the tab or the pane is not there.
    fn layout_pane(&self, at: PaneAt) -> Option<LayoutPaneRead<'_, Self::Bars>>;
    fn layout_mut(&mut self, at: PaneAt) -> Option<&mut PaneLayout<Self::Bars>>;
    /// The store beside every pane's `(tab, pane id)` in [`Self::layout_targets`]
    /// order, so the session reads the topology without a copy: every frame.
    fn store_and_ids(&mut self) -> (&mut LayoutStore, impl Iterator<Item = (u64, u64)> + '_);
    /// The focused pane of the active tab.
    fn focused_at(&self) -> PaneAt;
    /// Tell the session which workspace holds each tab
    /// (`LayoutSession::hold_workspaces`).
    fn hold_workspaces(&mut self);
    /// Take the pane's layout indicators off, views and workers alike.
    fn detach_indicators(&mut self, at: PaneAt);
    /// Put a layout's saved set on the pane.
    fn materialize(&mut self, at: PaneAt, set: &[SavedIndicator]);
    /// Make the pane show `set`, keeping what it already shows of it.
    fn show(&mut self, at: PaneAt, set: &[SavedIndicator]);
    /// Bring out the pane's market drawings under its layout.
    fn bring_out_drawings(&mut self, at: PaneAt, now: Instant);
    /// Follow tabs that changed market or scope.
    fn follow_market_changes(&mut self, now: Instant);
    /// The market and role the pane's drawings belong to right now.
    fn drawing_key(&self, at: PaneAt) -> Option<DrawingKey>;
    /// The pane's live drawings; `None` when the pane is not there.
    fn drawings_mut(&mut self, at: PaneAt) -> Option<&mut Drawings<DrawingTool>>;
    /// See `quantick_drawings::desk::persist_changed`.
    fn persist_changed_drawings(&mut self, now: Instant);
}

/// The drawing an alert is about to bind to, checked and keyed.
struct AlertSource {
    at: PaneAt,
    /// The key its committed copy is stored under.
    key: DrawingKey,
    existing: Option<DurableDrawingRef>,
}

/// Promote exactly the selected live drawing to an alert target, then verify
/// its committed copy: the panes' edits are written first, so the check reads
/// what the trader sees; the identity, proposed from the store's path and
/// `entropy` unless the drawing already carries one, is stamped on the pane
/// and written before the book commits it.
///
/// # Errors
/// A refusal of [`alert_source`]; a carried identity from another source, no
/// entropy, a selector naming two drawings, or a failed commit.
pub fn resolve_alert_target<P: LayoutPanes>(
    panes: &mut P,
    book: &WorkspaceBookStore,
    selector: DrawingSelector,
    entropy: impl FnOnce(&mut [u8]) -> Result<(), ()>,
    now: Instant,
) -> Result<DurableDrawingRef, TargetResolveError> {
    panes.persist_changed_drawings(now);
    let AlertSource { at, key, existing } = alert_source(panes, selector)?;
    let path = panes.layout_store().market().path();
    let id = selector.drawing_id;
    let proposed =
        quantick_stores::market_settings::propose_identity(path, &key, id, existing, entropy)?;
    let identity = panes
        .drawings_mut(at)
        .ok_or(TargetResolveError::Missing)?
        .ensure_identity(DrawingId(id), proposed)
        .map_err(|_| TargetResolveError::Ambiguous)?;
    panes.persist_changed_drawings(now);
    book.commit_drawing_identity(panes.layout_store_mut(), &key, &identity, now)?;
    Ok(identity)
}

/// Check that the selected drawing can be promoted to an alert target now:
/// the pane is on its current source, no gesture on it or on a pane holding
/// the same marks may hold stale undo state.
fn alert_source<P: LayoutPanes>(
    panes: &P,
    selector: DrawingSelector,
) -> Result<AlertSource, TargetResolveError> {
    use TargetResolveError as Error;
    let mut on_tab = panes.layout_targets().filter(|at| at.0 == selector.tab_id);
    let at = on_tab
        .find(|&at| {
            panes
                .layout_pane(at)
                .is_some_and(|pane| pane.id == selector.pane_id)
        })
        .ok_or(Error::Missing)?;
    let pane = panes.layout_pane(at).ok_or(Error::Missing)?;
    let mut key = panes.drawing_key(at).ok_or(Error::Missing)?;
    if pane.layout.drawings_key.as_ref() != Some(&key) || pane.layout.is_behind() {
        return Err(Error::SourceChanged);
    }
    if pane.facts.gesture_in_flight {
        return Err(Error::Busy);
    }
    // Ids are unique in a store; one this pane does not show is not its to name.
    let shown = pane.drawings.shown_by_id(DrawingId(selector.drawing_id));
    let shown = shown.ok_or(Error::Missing)?;
    if shown.all_timeframes() {
        key = key.all_timeframes_key();
    }
    let existing = shown.durable_identity.clone();
    // Known mirrors may hold stale undo state while a gesture is active.
    let mut shown = panes
        .layout_targets()
        .filter_map(|at| panes.layout_pane(at));
    if shown.any(|pane| {
        let held = pane.layout.drawings_key.as_ref();
        held.is_some_and(|held| held.same_scope(&key)) && pane.facts.gesture_in_flight
    }) {
        return Err(Error::Busy);
    }
    Ok(AlertSource { at, key, existing })
}

/// The panes lent with the time the operation happens at.
pub struct LayoutOps<'a, P> {
    pub panes: &'a mut P,
    /// When this operation happens, read once for all of it: it starts the
    /// layout store's save clock and the drawings' follow-up.
    pub now: Instant,
}

/// How many panes show strip layout `layout`, on it or on a copy: the panes
/// its delete moves. Counted, not collected: read every frame.
pub fn panes_on_count<P: LayoutPanes>(panes: &P, layout: LayoutId) -> usize {
    let session = panes.layout_store().session();
    let shown = panes
        .layout_targets()
        .filter_map(|at| panes.layout_pane(at));
    shown
        .filter(|pane| session.shows_origin(&pane.layout.view, layout))
        .count()
}

/// The confirmation deleting `layout` waits on; `None` once it is gone.
pub fn delete_prompt<P: LayoutPanes>(panes: &P, layout: LayoutId) -> Option<Prompt> {
    let name = &panes.layout_store().book().get(layout)?.name;
    Some(Prompt::layout_delete(name, panes_on_count(panes, layout)))
}

/// Where the pane with `id` stands.
pub fn pane_address<P: LayoutPanes>(panes: &P, id: u64) -> Option<PaneAt> {
    let mut targets = panes.layout_targets();
    targets.find(|&at| panes.layout_pane(at).is_some_and(|pane| pane.id == id))
}

impl<P: LayoutPanes> LayoutOps<'_, P> {
    fn mark_dirty(&mut self) {
        self.panes.layout_store_mut().mark_changed(self.now);
    }

    fn facts(&self, at: PaneAt) -> PaneFacts {
        self.panes
            .layout_pane(at)
            .map_or(PaneFacts::default(), |pane| pane.facts)
    }

    /// The saved set of layout `id`, empty when it is gone.
    fn set_of(&self, id: LayoutId) -> Vec<SavedIndicator> {
        let book = self.panes.layout_store().book();
        book.get(id)
            .map(|layout| layout.indicators.clone())
            .unwrap_or_default()
    }

    /// Attach the session's read-only membership view to a built pane.
    pub fn register(&mut self, at: PaneAt) -> Result<u64, LayoutError> {
        let pane = self.panes.layout_pane(at).ok_or(LayoutError::Unknown)?;
        let (id, named) = (pane.id, pane.layout.layout_id());
        let (tab, _) = at;
        let view = self
            .panes
            .layout_store_mut()
            .session_mut()
            .register_in(tab, id, named);
        if let Some(layout) = self.panes.layout_mut(at) {
            layout.view = view;
            layout.opening = None;
        }
        Ok(id)
    }

    /// Give a pane its strip layout's name for its header.
    pub fn refresh_label(&mut self, at: PaneAt) {
        let book = self.panes.layout_store().book();
        let named = self
            .panes
            .layout_pane(at)
            .and_then(|pane| pane.layout.layout_id());
        let name = named
            .and_then(|id| book.get(book.strip_layout(id)))
            .map(|layout| layout.name.clone())
            .unwrap_or_default();
        if let Some(layout) = self.panes.layout_mut(at) {
            layout.label = name;
        }
    }

    /// Every pane's label, after a rename.
    pub fn refresh_labels(&mut self) {
        let targets: Vec<PaneAt> = self.panes.layout_targets().collect();
        for at in targets {
            self.refresh_label(at);
        }
    }

    /// Execute the session's selection effects in the order it gives them.
    fn apply_selection(&mut self, at: PaneAt, selection: Selection) -> Result<(), LayoutError> {
        let mut committed = None;
        for effect in selection.effects() {
            match effect {
                LayoutEffect::DetachIndicators => self.panes.detach_indicators(at),
                LayoutEffect::CommitMembership => {
                    let session = self.panes.layout_store_mut().session_mut();
                    committed = Some(session.commit_selection(selection)?);
                }
                LayoutEffect::MaterializeIndicators => {
                    let set = self.set_of(selection.to());
                    self.panes.materialize(at, &set);
                }
                LayoutEffect::RefreshLabel => self.refresh_label(at),
                LayoutEffect::CommitDefault => {
                    let committed = committed.take().ok_or(LayoutError::Unknown)?;
                    let session = self.panes.layout_store_mut().session_mut();
                    session.finish_selection(committed)?;
                }
                LayoutEffect::MarkDirty => self.mark_dirty(),
            }
        }
        Ok(())
    }

    /// Make `id` the layout one pane shows: its layout slots and scoped
    /// drawings are replaced by the new layout's. Panes on other layouts are
    /// untouched; the book's default moves to `id`, so the next pane to open
    /// takes what the trader last picked. `false` when it already showed it.
    pub fn switch(&mut self, at: PaneAt, id: LayoutId) -> Result<bool, LayoutError> {
        let pane = self.register(at)?;
        let session = self.panes.layout_store().session();
        let selection = session.select(pane, id, self.facts(at))?;
        self.apply_selection(at, selection)?;
        if !selection.changed() {
            return Ok(false);
        }
        // Onto the tab's copy now, so an edit before the next frame is the tab's.
        self.own_copies();
        self.panes.follow_market_changes(self.now);
        let (tab, side) = at;
        let book = self.panes.layout_store().book();
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "LAYOUT_SWITCHED",
            tab,
            pane = side.index(),
            from = selection.from().0,
            to = id.0,
            name = %book.get(id).map_or("", |layout| layout.name.as_str()),
            action = "pane_rematerialized",
            "a pane changed layout"
        );
        Ok(true)
    }

    /// Add a layout and put it on the pane at `at`. The switch is checked
    /// before the layout is made, so a refusal leaves the strip as it was.
    pub fn create_at(&mut self, at: PaneAt, name: Option<&str>) -> Result<LayoutId, LayoutError> {
        let pane = self.register(at)?;
        let facts = self.facts(at);
        let session = self.panes.layout_store_mut().session_mut();
        let id = session.create_for(pane, name, facts)?;
        self.mark_dirty();
        self.switch(at, id)?;
        Ok(id)
    }

    /// Rename a layout; every header showing it follows.
    pub fn rename(&mut self, id: LayoutId, name: &str) -> Result<bool, LayoutError> {
        let changed = self
            .panes
            .layout_store_mut()
            .session_mut()
            .rename(id, name)?;
        if changed {
            self.refresh_labels();
            self.mark_dirty();
        }
        Ok(changed)
    }

    /// Delete a layout. Every pane showing it moves to its left neighbour
    /// first: a refusal midway moves none. Returns the layout the panes moved
    /// to, which the host retargets the deleted layout's marks onto.
    pub fn delete(&mut self, id: LayoutId) -> Result<LayoutId, LayoutError> {
        // Include unseeded panes named by an opening request without materializing them.
        let targets: Vec<PaneAt> = self.panes.layout_targets().collect();
        for &at in &targets {
            self.register(at)?;
        }
        let panes = &*self.panes;
        let facts = targets.iter().filter_map(|&at| panes.layout_pane(at));
        let facts = facts.map(|pane| (pane.id, pane.facts));
        let selections = panes.layout_store().session().plan_delete(id, facts)?;
        for selection in selections {
            let at = pane_address(self.panes, selection.pane()).ok_or(LayoutError::Unknown)?;
            self.switch(at, selection.to())?;
        }
        let to = self
            .panes
            .layout_store_mut()
            .session_mut()
            .finish_delete(id)?;
        self.mark_dirty();
        Ok(to)
    }

    /// Every pane of `tab` onto the workspace's starter layout; `apply: false`
    /// only checks that it could.
    pub fn workspace_starter(&mut self, tab: u64, apply: bool) -> Result<(), LayoutError> {
        let targets = self.panes.layout_targets().filter(|&(held, _)| held == tab);
        let targets: Vec<PaneAt> = targets.collect();
        if targets.is_empty() {
            return Err(LayoutError::Unknown);
        }
        if targets.iter().any(|&at| self.facts(at).gesture_in_flight) {
            return Err(LayoutError::GestureInFlight);
        }
        self.panes
            .layout_store()
            .book()
            .clone()
            .workspace_starter()?;
        if apply {
            let layout = self
                .panes
                .layout_store_mut()
                .session_mut()
                .workspace_starter()?;
            for at in targets {
                self.switch(at, layout)?;
            }
            self.mark_dirty();
        }
        Ok(())
    }

    /// Every seeded pane on its workspace's copy of its strip layout; see
    /// `quantick_workspace::session::LayoutSession::own_copies`. Runs every
    /// frame: a quiet one allocates nothing here.
    pub fn own_copies(&mut self) {
        self.panes.hold_workspaces();
        let (store, ids) = self.panes.store_and_ids();
        let owned = store.session_mut().own_copies(ids);
        let sets = self.panes.layout_store().session().sets_of(owned.reshow);
        self.show_sets(sets);
        if owned.changed {
            self.mark_dirty();
        }
    }

    /// Tab `tab`'s panes show `recipe`'s sets, landed on the workspace's
    /// own copies; `told` as `quantick_workspace::session::LayoutSession::landing_sets`
    /// reads it.
    pub fn show_recipe(&mut self, tab: u64, recipe: &WorkspaceRecipe, told: bool) {
        self.own_copies();
        let panes = &*self.panes;
        let sets: Vec<_> = (panes.layout_targets().filter(|at| at.0 == tab))
            .filter_map(|at| Some((panes.layout_pane(at)?.id, recipe.for_pane(at.1.index()).0)))
            .collect();
        let shown = self
            .panes
            .layout_store_mut()
            .session_mut()
            .landing_sets(sets, told);
        self.show_sets(shown);
    }

    /// Each pane named shows its set, in whichever tab it stands.
    pub fn show_sets(&mut self, sets: Vec<(u64, Vec<SavedIndicator>)>) {
        for (pane, set) in sets {
            if let Some(at) = pane_address(self.panes, pane) {
                self.panes.show(at, &set);
            }
        }
    }

    /// The `QUANTICK_PANE_LAYOUTS` hook: one name per pane address of `tab`,
    /// comma-separated, named through
    /// `quantick_workspace::session::LayoutSession::hook_layout`. Returns the
    /// context panes not built yet — the stack lands a frame later — with the
    /// layout the host tells each to open on; a built pane is switched now.
    pub fn pane_layouts_hook(&mut self, tab: u64, names: &str) -> Vec<(PaneAt, LayoutId)> {
        let mut opening = Vec::new();
        for (index, name) in names.split(',').enumerate() {
            let session = self.panes.layout_store_mut().session_mut();
            let Some((id, created)) = session.hook_layout(index, name) else {
                continue;
            };
            if created {
                self.mark_dirty();
            }
            let at = (tab, PaneSide::from_index(index));
            if self.panes.layout_pane(at).is_none() {
                opening.push((at, id));
                continue;
            }
            if let Err(error) = self.switch(at, id) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PANE_LAYOUTS_HOOK_REFUSED",
                    layout = %name.trim(),
                    pane = index,
                    %error,
                    action = "entry_ignored",
                    "QUANTICK_PANE_LAYOUTS could not switch the pane"
                );
            }
        }
        opening
    }

    /// Panes that appeared since last frame — a tab opened, a split built —
    /// take a layout: the one a restored workspace named for them, else the
    /// focused pane's, else the book's default. Its indicators go on, and
    /// their market's drawings under it come out. Allocates nothing while
    /// every pane is seeded: it runs every frame.
    pub fn seed_new(&mut self) {
        let panes = &*self.panes;
        let unseeded = panes.layout_targets().filter(|&at| {
            panes
                .layout_pane(at)
                .is_some_and(|pane| !pane.layout.seeded())
        });
        let unseeded: Vec<PaneAt> = unseeded.collect();
        if unseeded.is_empty() {
            return;
        }
        let focused = self.panes.focused_at();
        let id_at = |panes: &P, at| panes.layout_pane(at).map(|pane| pane.id);
        for at in unseeded {
            let Ok(pane) = self.register(at) else {
                continue;
            };
            let flow = id_at(self.panes, (at.0, PaneSide::Flow));
            let focused = id_at(self.panes, focused);
            let session = self.panes.layout_store_mut().session_mut();
            let Some(layout) = session.seed(pane, flow, focused) else {
                continue;
            };
            let set = self.set_of(layout);
            self.panes.materialize(at, &set);
            self.panes.bring_out_drawings(at, self.now);
            self.refresh_label(at);
        }
    }

    /// Everything a frame owes the layouts: seed panes that just appeared,
    /// follow tabs that changed market, notice drawings that changed, and
    /// write the file once the last change has settled.
    pub fn maintain(&mut self, book: &WorkspaceBookStore) {
        // First, so a twin brought to a claimed or left set has no edit to lose.
        self.panes.persist_changed_drawings(self.now);
        self.seed_new();
        self.panes.follow_market_changes(self.now);
        self.panes.persist_changed_drawings(self.now);
        book.persist_drawings(self.panes.layout_store_mut(), self.now, false);
    }

    /// Write the file now, whatever the debounce says: the way out on exit,
    /// and the moment before a bundle export reads it.
    pub fn flush(&mut self, book: &WorkspaceBookStore) {
        self.panes.persist_changed_drawings(self.now);
        book.persist_drawings(self.panes.layout_store_mut(), self.now, true);
    }

    /// The drawing key of pane `pane` on tab `tab`, the scope its autosave
    /// is read or set on; `settle` first carries the drawings in flight, as a
    /// change of that autosave must.
    pub fn autosave_key(&mut self, (tab, pane): (u64, u64), settle: bool) -> Option<DrawingKey> {
        if settle {
            self.panes.follow_market_changes(self.now);
            self.panes.persist_changed_drawings(self.now);
        }
        let panes = &*self.panes;
        let mut targets = panes.layout_targets();
        let at = targets
            .find(|&at| at.0 == tab && panes.layout_pane(at).is_some_and(|read| read.id == pane))?;
        panes.drawing_key(at)
    }
}
