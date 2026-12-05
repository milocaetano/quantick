//! How the app keeps every pane equal to *its* layout ([`crate::layouts`]):
//! the indicator fan-out, the drawings a market keeps, and the layout
//! operations the strip, the menu, the keyboard and the control plane all
//! call.
//!
//! The adapter borrows only layout-related ports. The headless session owns
//! document and membership policy; this shell executes its ordered effects.
//!
//! **A layout per pane.** The workspace holds one book of layouts, and each
//! pane shows one of them ([`ChartPane::layout_id`]). Two panes side by side
//! may show two — a CVD on the flow chart, a lone average on the context
//! chart — or the same one, in which case they are two readings of one set
//! and are kept equal. The strip and the number keys switch the *focused*
//! pane; a pane that opens takes the focused pane's layout. The book's
//! `active` is the trader's last pick, and the default for a pane that has
//! none.
//!
//! **Indicators: the layout is edited, then mirrored to its panes.** An edit
//! on one pane — add, remove, hide, retune, restyle — is written into that
//! pane's layout entry *from the edit itself* (the kind added, the index
//! removed, the values the trader committed) and then applied to every other
//! pane showing the same layout, in every tab, by *layout index*: the n-th
//! indicator of a pane is the n-th of every pane on that layout. Nothing here
//! reads a view back to learn what the layout holds: a view is the worker's
//! answer, which lands later and may be a preview the trader will discard.
//!
//! Operator-attached scripts (the annotate tier) stay on the pane they were
//! attached to and out of every layout: they are an agent's overlay, removed
//! by the agent, and were never part of what a trader keeps.
//!
//! **Drawings: put away and brought out.** Each pane holds what one
//! [`DrawingKey`] shows at its bars (`market_settings::pane_marks`);
//! `quantick_drawings::desk` keeps every pane level with the market store, and
//! [`desk`] lends it the panes.

use crate::state::BarConfiguration;
use quantick_drawings::{PaneMarks, retarget_layout};
use quantick_ui_model::layout_ops::{self, LayoutOps, LayoutPaneRead, LayoutPanes, PaneAt};
use quantick_workspace::drawing_identity::DurableDrawingRef as DurableIdentity;
use quantick_workspace::pane_layout::PaneLayout;
use std::time::Instant;

use crate::indicator_worker::{IndicatorCommand, SlotId};
use crate::layouts::{DrawingKey, LayoutBook, LayoutError, LayoutId};
use crate::pane::{ChartPane, PaneSide};
use quantick_stores::indicator_state::SavedIndicator;

use super::{TabSlot, workspace_calls::WorkspaceCalls};
use crate::control::layout::{LayoutOwner, LayoutTab};
use crate::workspace_store::LayoutStore;
use quantick_stores::market_settings;

mod bar_progress;
mod desk;
mod indicators;
pub(super) use indicators::saved_inputs;
pub(crate) use indicators::set_indicator_mouse_vertical_line;
mod strip;

/// A pane's side of the market store (see `quantick_drawings::PaneMarks`).
fn marks_of(pane: &mut ChartPane) -> PaneMarks<'_, BarConfiguration> {
    let now = *pane.core.series.state.spec();
    let (drawings, layout) = (&mut pane.core.drawings, &mut pane.layout);
    let rule = BarConfiguration::to_config_string;
    PaneMarks {
        drawings,
        layout,
        now,
        rule,
    }
}

/// Read-only layout projection over the actual session and current pane topology.
pub(crate) struct LayoutRead<'a> {
    pub(super) tabs: &'a crate::app::arrangement_host::ArrangementHost,
    pub(super) store: &'a LayoutStore,
}
impl<'a> LayoutRead<'a> {
    /// A drawing gesture in flight on a pane holding `from`'s or `to`'s marks.
    pub(crate) fn drawing_gesture_on(&self, feed: &str, from: &str, to: &str) -> bool {
        self.tabs.iter_with_ids().any(|(_, tab)| {
            tab.panes().any(|(pane, _)| {
                pane.drawings.in_gesture() && pane.layout.holds_marks_of(feed, [from, to])
            })
        })
    }

    pub(crate) fn layouts(&self) -> &'a LayoutBook {
        self.store.book()
    }
    pub(crate) fn pane_layout(&self, tab: u64, side: PaneSide) -> LayoutId {
        let named = self
            .tabs
            .by_id(tab)
            .and_then(|tab| tab.pane_at(side.index()))
            .and_then(ChartPane::layout_id);
        self.store.session().strip_layout_of(named)
    }
    pub(crate) fn focused_pane_layout(&self) -> LayoutId {
        let tab = &self.tabs[self.tabs.active_index()];
        self.pane_layout(self.tabs.active_id(), tab.focused_side())
    }
    /// The indicators the focused pane shows, or would show, on strip layout `id`.
    pub(crate) fn shown_count(&self, id: LayoutId) -> usize {
        let pane = self.tabs[self.tabs.active_index()].focused_pane().id;
        self.store.session().shown_count(pane, id)
    }
}

/// Layout shell ports. No application root or unrelated workspace/surface state is reachable.
pub(crate) struct LayoutAdapter<'a> {
    pub(super) tabs: &'a mut crate::app::arrangement_host::ArrangementHost,
    pub(super) active: usize,
    pub(super) indicators: &'a mut super::indicator_manager::IndicatorState,
    pub(super) store: &'a mut crate::workspace_store::LayoutStore,
    pub(super) book: &'a quantick_stores::workspaces::WorkspaceBookStore,
    pub(super) drawing_chrome: &'a mut crate::surfaces::DrawingChromeSurface,
    pub(super) toast: &'a mut crate::surfaces::ToastSurface,
    pub(super) indicator_settings:
        &'a mut crate::surfaces::indicator_settings::IndicatorSettingsSurface,
    pub(super) dialogs: &'a mut crate::surfaces::layout_dialogs::LayoutDialogsSurface,
}

/// The layouts and the market store this cockpit opens with, the drawings an
/// older file left in its layouts already moved to their markets.
pub(super) fn open_layout_store(config: &crate::config::AppConfig) -> LayoutStore {
    market_settings::open_cockpit(
        config.clone(),
        crate::store_home::path(quantick_stores::layouts::LAYOUTS_FILE),
        crate::store_home::path(quantick_stores::indicator_state::STATE_FILE),
        crate::store_home::path(quantick_stores::market_settings::MARKET_SETTINGS_FILE),
    )
}

impl LayoutAdapter<'_> {
    pub(super) fn reads(&self) -> LayoutRead<'_> {
        let (tabs, store) = (&*self.tabs, &*self.store);
        LayoutRead { tabs, store }
    }

    pub(crate) fn drawing_autosave(
        &mut self,
        tab: u64,
        pane: u64,
        on: Option<bool>,
    ) -> Result<(bool, bool), String> {
        if on.is_some() {
            self.follow_market_changes();
            self.persist_changed_drawings();
        }
        let key = self
            .tabs
            .by_id(tab)
            .and_then(|tab| tab.panes().find(|(held, _)| held.id == pane))
            .and_then(|(_, side)| self.drawing_key((tab, side)))
            .ok_or_else(|| "the drawing scope is not available for this pane".to_owned())?;
        self.book
            .drawing_autosave(self.store, &key, on, Instant::now())
    }
    /// Promote exactly the selected live object, then verify its committed copy.
    pub(crate) fn resolve_alert_target(
        &mut self,
        selector: quantick_control_handlers::wire::alerts::DrawingSelector,
    ) -> Result<
        quantick_alerts::DurableDrawingRef,
        quantick_control_handlers::wire::alerts::TargetResolveError,
    > {
        use quantick_control_handlers::wire::alerts::TargetResolveError as Error;
        self.persist_changed_drawings();
        let layout_ops::AlertSource { at, key, existing } =
            layout_ops::alert_source(self, selector)?;
        let id = quantick_drawings::DrawingId(selector.drawing_id);
        let proposed = market_settings::propose_identity(
            self.store.market().path(),
            &key,
            id.0,
            existing,
            |bytes| getrandom::fill(bytes).map_err(|_| ()),
        )?;
        let identity = self
            .pane_mut_at(at.0, at.1)
            .ok_or(Error::Missing)?
            .drawings
            .ensure_identity(id, proposed)
            .map_err(|_| Error::Ambiguous)?;
        self.persist_changed_drawings();
        self.book
            .commit_drawing_identity(self.store, &key, &identity, Instant::now())?;
        Ok(identity)
    }

    /// Take every indicator off every pane.
    ///
    /// Straight off each pane's own collection rather than by walking
    /// `slot_kinds`: that list is bookkeeping for the state *file*, and an
    /// indicator can be on a pane without being in it — the autostart hooks
    /// add without registering, and `exclude_from_layout` removes
    /// an entry while leaving the indicator on screen. Clearing the list
    /// would have left those behind for the imported set to stack on top of.
    pub(super) fn clear_indicators(&mut self) {
        /// Empty one pane, view and worker alike.
        fn strip(pane: &mut crate::pane::ChartPane) {
            let slots: Vec<SlotId> = pane.indicators.all().iter().map(|view| view.slot).collect();
            for slot in slots {
                pane.indicators.remove(slot);
                pane.indicator_worker.send(IndicatorCommand::Remove(slot));
            }
        }
        for tab in self.tabs.iter_mut() {
            // Every pane the tab holds, not the two it used to. `panes_mut`
            // rather than `pane_mut(Time)`: the latter falls back to the flow
            // pane when a tab was never split, which would strip it twice, and
            // it stops at the *first* context chart — so the second stacked
            // chart kept its indicators while `slot_kinds` was cleared out from
            // under them, and the imported set stacked on top.
            for pane in tab.panes_mut() {
                strip(pane);
            }
        }
        self.indicators.registry.clear();
        self.mark_layouts_dirty();
    }

    fn note_workspace(&mut self, message: String) {
        crate::surfaces::toast::note(self.toast, message, Instant::now());
    }

    // ------------------------------------------------------------------
    // Boot and file
    // ------------------------------------------------------------------

    /// Record that the book changed. The flag and the clock are stamped
    /// together inside [`crate::workspace_store::LayoutStore`]; here they were
    /// two assignments a caller could half-perform.
    fn mark_layouts_dirty(&mut self) {
        self.store.mark_changed(Instant::now());
    }

    /// Everything the frame owes the layouts: seed panes that just appeared,
    /// follow tabs that changed market, notice drawings that changed, and
    /// write the file once the last change has settled.
    pub(super) fn maintain_layouts(&mut self) {
        // First, so a twin brought to a claimed or left set has no edit to lose.
        self.persist_changed_drawings();
        self.seed_new_panes();
        self.follow_market_changes();
        self.persist_changed_drawings();
        self.book
            .persist_drawings(self.store, Instant::now(), false);
    }

    /// Write the file now, whatever the debounce says — the way out on exit,
    /// and the moment before a bundle export reads it.
    pub(super) fn flush_layouts(&mut self) {
        self.persist_changed_drawings();
        self.book.persist_drawings(self.store, Instant::now(), true);
    }

    // ------------------------------------------------------------------
    // Which pane shows which layout
    // ------------------------------------------------------------------

    /// The panes lent to [`quantick_ui_model::layout_ops`] at this instant.
    pub(super) fn ops(&mut self) -> LayoutOps<'_, Self> {
        let now = Instant::now();
        LayoutOps { panes: self, now }
    }

    /// See [`LayoutOps::own_copies`].
    pub(in crate::app) fn own_indicator_copies(&mut self) {
        self.ops().own_copies();
    }

    /// See [`layout_ops::panes_on_count`].
    pub(in crate::app) fn panes_on_count(&self, layout: LayoutId) -> usize {
        layout_ops::panes_on_count(self, layout)
    }

    /// Switch the focused pane of the active tab — what the strip, the View
    /// menu and `Alt+N` do.
    pub(crate) fn switch_layout(&mut self, id: LayoutId) -> Result<bool, LayoutError> {
        let at = self.focused_at();
        self.ops().switch(at, id)
    }

    /// Switch the focused pane to the layout at strip position `index`.
    pub(crate) fn switch_layout_index(&mut self, index: usize) -> Result<bool, LayoutError> {
        let id = self.layout_book().at(index).ok_or(LayoutError::Unknown)?.id;
        self.switch_layout(id)
    }

    /// Delete a layout. Every pane showing it moves to its left neighbour
    /// first, its marks only once it is gone: a refusal midway moves none.
    pub(crate) fn delete_layout(&mut self, id: LayoutId) -> Result<(), LayoutError> {
        let to = self.ops().delete(id)?;
        let panes = self.tabs.iter_mut().flat_map(|tab| tab.panes_mut());
        let settings = self.store.market_mut().settings_mut();
        if retarget_layout(settings, id, to, panes.map(marks_of)) {
            self.store.market_mut().mark_changed(Instant::now());
        }
        Ok(())
    }

    /// See [`LayoutOps::pane_layouts_hook`], on the active tab.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) fn apply_pane_layouts_hook(&mut self, names: &str) {
        let tab = self.tabs.active_id();
        self.ops().pane_layouts_hook(tab, names);
    }

    /// Whether `side` names a pane the tab has built — `Tab::pane` answers
    /// with the flow pane for a context slot that does not exist yet, which
    /// a caller about to switch a pane must not mistake for the flow pane.
    fn pane_is_real(&self, tab: u64, side: PaneSide) -> bool {
        self.pane_at(tab, side).is_some()
    }

    // ------------------------------------------------------------------
    // Indicators
    // ------------------------------------------------------------------

    /// One pane by address, or `None` when the tab or the pane is not there.
    ///
    /// Through `Tab::pane_at`, never `Tab::pane`: the latter answers a
    /// context slot the stack does not have with the *flow* pane, so a bad
    /// address would silently retarget an indicator, a drawing set or a
    /// layout onto the wrong chart instead of being refused.
    fn pane_mut_at(&mut self, tab: u64, side: PaneSide) -> Option<&mut ChartPane> {
        self.tabs
            .by_id_mut(tab)
            .and_then(|candidate| candidate.pane_at_mut(side.index()))
    }

    /// See [`Self::pane_mut_at`].
    fn pane_at(&self, tab: u64, side: PaneSide) -> Option<&ChartPane> {
        self.tabs
            .by_id(tab)
            .and_then(|candidate| candidate.pane_at(side.index()))
    }

    /// See [`LayoutOps::seed_new`].
    pub(super) fn seed_new_panes(&mut self) {
        self.ops().seed_new();
    }

    // ------------------------------------------------------------------
    // Drawings: `quantick_drawings::desk` decides, over the panes [`desk`] lends
    // ------------------------------------------------------------------

    /// The market a tab's panes are showing: see `market_settings::shown_market`.
    fn market_of(tab: &crate::tab::Tab) -> (&str, &str) {
        let recording = tab.link.replay.as_ref().map(|_| tab.symbol.as_str());
        let live = (tab.active.0.as_str(), tab.active.1.as_str());
        quantick_workspace::market_settings::shown_market(live, recording)
    }

    /// The panes lent to `quantick_drawings::desk`, and the store beside them.
    fn desk(&mut self) -> (desk::DeskPort<'_>, &mut LayoutStore) {
        let (tabs, book) = (&mut *self.tabs, self.book);
        let drawing_chrome = &mut *self.drawing_chrome;
        let port = desk::DeskPort {
            tabs,
            book,
            drawing_chrome,
        };
        (port, &mut *self.store)
    }

    /// See `quantick_drawings::desk::carry_roll`.
    pub(crate) fn carry_market_drawings(&mut self, feed: &str, from: &str, to: &str) -> usize {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::carry_roll(&mut panes, store, feed, from, to, Instant::now())
    }

    /// See `quantick_drawings::desk::follow_market_changes`.
    pub(super) fn follow_market_changes(&mut self) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::follow_market_changes(&mut panes, store, Instant::now());
    }

    /// See `quantick_drawings::desk::persist_changed`.
    pub(super) fn persist_changed_drawings(&mut self) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::persist_changed(&mut panes, store, Instant::now());
    }
}

/// The app's panes lent to [`quantick_ui_model::layout_ops`]: the tabs, the
/// indicator workers, the drawing desk and the workspace book.
impl LayoutPanes for LayoutAdapter<'_> {
    type Bars = BarConfiguration;
    fn layout_store(&self) -> &LayoutStore {
        self.store
    }
    fn layout_store_mut(&mut self) -> &mut LayoutStore {
        self.store
    }
    fn layout_targets(&self) -> impl Iterator<Item = PaneAt> + '_ {
        let tabs = self.tabs.iter_with_ids();
        tabs.flat_map(|(id, tab)| tab.sides().map(move |side| (id, side)))
    }
    fn layout_pane(&self, (tab, side): PaneAt) -> Option<LayoutPaneRead<'_, BarConfiguration>> {
        let pane = self.pane_at(tab, side)?;
        let (id, layout, facts) = (pane.id, &pane.layout, pane.layout_facts());
        Some(LayoutPaneRead { id, layout, facts })
    }
    fn layout_mut(&mut self, (tab, side): PaneAt) -> Option<&mut PaneLayout<BarConfiguration>> {
        Some(&mut self.pane_mut_at(tab, side)?.layout)
    }
    fn store_and_ids(&mut self) -> (&mut LayoutStore, impl Iterator<Item = (u64, u64)> + '_) {
        let tabs = self.tabs.iter_with_ids();
        let ids = tabs.flat_map(|(id, tab)| tab.panes().map(move |(pane, _)| (id, pane.id)));
        (&mut *self.store, ids)
    }
    fn focused_at(&self) -> PaneAt {
        (self.tabs.active_id(), self.tabs[self.active].focused_side())
    }
    fn hold_workspaces(&mut self) {
        let (held, book) = (self.book.tab_holdings(), self.book.book());
        self.store
            .session_mut()
            .hold_workspaces(held, |tab| book.differs(tab));
    }
    fn detach_indicators(&mut self, at: PaneAt) {
        self.indicator_layout().remove_layout_indicators(at);
    }
    fn materialize(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        self.indicator_layout().materialise(at, set);
    }
    fn show(&mut self, at: PaneAt, set: &[SavedIndicator]) {
        self.indicator_layout().show(at, set);
    }
    fn bring_out_drawings(&mut self, at: PaneAt, now: Instant) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::bring_out(&mut panes, store, at, now);
    }
    fn follow_market_changes(&mut self, now: Instant) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::follow_market_changes(&mut panes, store, now);
    }
    /// See `quantick_drawings::desk::DeskPanes::drawing_key`.
    fn drawing_key(&self, at: PaneAt) -> Option<DrawingKey> {
        desk::drawing_key(self.tabs, self.book, self.store, at)
    }
    fn shown_drawing(
        &self,
        (tab, side): PaneAt,
        id: u64,
    ) -> Option<(bool, Option<DurableIdentity>)> {
        let drawings = &self.pane_at(tab, side)?.drawings;
        let shown = drawings.shown_by_id(quantick_drawings::DrawingId(id))?;
        Some((shown.all_timeframes(), shown.durable_identity.clone()))
    }
    #[cfg(any(feature = "scenario-harness", test))]
    fn open_on(&mut self, (tab, side): PaneAt, id: LayoutId) {
        if let Some(tab) = self.tabs.by_id_mut(tab) {
            tab.canvas.set_opening_layout(side, id);
        }
    }
}

/// The owner the control plane's layout calls write through, lent by
/// `WorkspaceCalls` to the blanket `LayoutHost`.
impl LayoutOwner for LayoutAdapter<'_> {
    fn layout_book(&self) -> &LayoutBook {
        self.store.book()
    }
    fn focused_pane_layout(&self) -> LayoutId {
        self.reads().focused_pane_layout()
    }
    fn shown_count(&self, layout: LayoutId) -> usize {
        self.reads().shown_count(layout)
    }
    /// See [`LayoutOps::switch`].
    fn switch_pane_layout(
        &mut self,
        tab: u64,
        side: PaneSide,
        id: LayoutId,
    ) -> Result<bool, LayoutError> {
        self.ops().switch((tab, side), id)
    }

    /// Add a layout and put it on the focused pane — a new tab opens where
    /// it was made, which is what a `+` on a strip means everywhere else.
    ///
    /// The switch is checked before the layout is made, so a refusal leaves
    /// the strip as it was rather than with a tab nobody asked to keep.
    fn create_layout(&mut self, name: Option<&str>) -> Result<LayoutId, LayoutError> {
        let at = self.focused_at();
        self.ops().create_at(at, name)
    }

    fn rename_layout(&mut self, id: LayoutId, name: &str) -> Result<bool, LayoutError> {
        self.ops().rename(id, name)
    }

    /// Move a context chart within a tab's stack, and move everything keyed
    /// by its position with it.
    ///
    /// The slot bookkeeping (`slot_kinds`, the operator's slots, the pending
    /// hides and styles) names a context chart by its slot. A move that left it
    /// behind would have the layout address the wrong pane's slots. The drawings
    /// travel with the pane: their key names its role, not its place. The one
    /// door for the View menu and the control
    /// plane, so neither can forget the second half.
    fn move_context_pane(&mut self, tab_id: u64, from: usize, to: usize) -> bool {
        let Some(tab) = self.tabs.by_id_mut(tab_id) else {
            return false;
        };
        if !tab.move_context_pane(tab_id, from, to) {
            return false;
        }
        self.indicators.registry.move_context_pane(tab_id, from, to);
        self.indicator_settings.update(
            quantick_ui_model::indicator_settings::Intent::ContextPaneMoved {
                tab: tab_id,
                from,
                to,
            },
        );
        true
    }
    fn layout_tab(&mut self, index: usize) -> Option<&mut dyn LayoutTab> {
        Some(self.tabs.get_mut(index)?)
    }
}

impl quantick_control_handlers::TabDirectory for LayoutAdapter<'_> {
    fn active_tab_index(&self) -> usize {
        self.tabs.active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.tabs.position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.tabs.id_at(index)
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn LayoutOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        let runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        Box::new(layout_adapter!(runtime, calls.surfaces))
    }
}
