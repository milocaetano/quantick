//! How the app keeps every pane equal to *its* layout ([`quantick_workspace::layout_document`]):
//! the layout operations the strip, the menu, the keyboard and the control
//! plane all call. Which pane shows which layout is
//! `quantick_ui_model::layout_ops`'s; how an indicator edit reaches every
//! pane on a layout is `quantick_ui_model::indicator_layout`'s; the drawings
//! a market keeps are `quantick_drawings::desk`'s, over the panes [`desk`]
//! lends. This shell borrows only layout-related ports and executes their
//! ordered effects.

use crate::state::BarConfiguration;
use quantick_drawings::{DrawingTool as Tool, PaneMarks, retarget_layout};
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::indicator_layout::{self, PaneAt};
use quantick_ui_model::layout_ops::{self, LayoutOps, LayoutPaneRead, LayoutPanes};
use quantick_workspace::drawing_identity::DurableDrawingRef as DurableIdentity;
use quantick_workspace::pane_layout::PaneLayout;
use std::time::Instant;

use crate::pane::{ChartPane, PaneSide};
use quantick_stores::indicator_state::SavedIndicator;
use quantick_workspace::layout_document::{LayoutBook, LayoutError, LayoutId};
use quantick_workspace::market_settings::DrawingKey;

use super::workspace_calls::WorkspaceCalls;
use crate::control::layout::{LayoutOwner, LayoutTab};
use quantick_stores::market_settings;
use quantick_workspace::layout_store::LayoutStore;

mod bar_progress;
mod desk;
mod indicators;
pub(super) use indicators::Tabs;
pub(crate) use indicators::set_indicator_mouse_vertical_line;
mod strip;

/// A pane's side of the market store (see `quantick_drawings::PaneMarks`).
fn marks_of(pane: &mut ChartPane) -> PaneMarks<'_, BarConfiguration> {
    let now = *pane.core.series.state.spec();
    let (drawings, layout) = (&mut pane.core.drawings, &mut pane.core.layout);
    let rule = BarConfiguration::to_config_string;
    PaneMarks {
        drawings,
        layout,
        now,
        rule,
    }
}

/// The panes by address: the one listing and lookup every port over the
/// tabs (indicators, drawings, layouts) lends.
///
/// Lookup through `Tab::pane_at`, never `Tab::pane`: the latter answers a
/// context slot the stack does not have with the *flow* pane, so a bad
/// address would silently retarget an indicator, a drawing set or a layout
/// onto the wrong chart instead of being refused.
pub(crate) trait PaneByAddress {
    /// Every pane there is, tab by tab, flow first per tab.
    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_;
    fn pane_at(&self, at: PaneAt) -> Option<&ChartPane>;
    fn pane_at_mut(&mut self, at: PaneAt) -> Option<&mut ChartPane>;
}
impl PaneByAddress for crate::app::arrangement_host::ArrangementHost {
    fn addresses(&self) -> impl Iterator<Item = PaneAt> + '_ {
        let tabs = self.iter_with_ids();
        tabs.flat_map(|(id, tab)| tab.panes().map(move |(_, side)| (id, side)))
    }
    fn pane_at(&self, (tab, side): PaneAt) -> Option<&ChartPane> {
        self.by_id(tab)?.pane_at(side.index())
    }
    fn pane_at_mut(&mut self, (tab, side): PaneAt) -> Option<&mut ChartPane> {
        self.by_id_mut(tab)?.pane_at_mut(side.index())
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
        indicator_layout::strip_layout(&Tabs(self.tabs), self.store, (tab, side))
    }
    fn focused(&self) -> PaneAt {
        let tab = &self.tabs[self.tabs.active_index()];
        (self.tabs.active_id(), tab.focused_side())
    }
    pub(crate) fn focused_pane_layout(&self) -> LayoutId {
        indicator_layout::strip_layout(&Tabs(self.tabs), self.store, self.focused())
    }
    /// See `indicator_layout::shown_count`, on the focused pane.
    pub(crate) fn shown_count(&self, id: LayoutId) -> usize {
        indicator_layout::shown_count(&Tabs(self.tabs), self.store, self.focused(), id)
    }
}

/// Layout shell ports. No application root or unrelated workspace/surface state is reachable.
pub(crate) struct LayoutAdapter<'a> {
    pub(super) tabs: &'a mut crate::app::arrangement_host::ArrangementHost,
    pub(super) active: usize,
    pub(super) indicators: &'a mut super::indicator_manager::IndicatorState,
    pub(super) store: &'a mut quantick_workspace::layout_store::LayoutStore,
    pub(super) book: &'a quantick_stores::workspaces::WorkspaceBookStore,
    pub(super) drawing_chrome: &'a mut crate::surfaces::DrawingChromeSurface,
    pub(super) toast: &'a mut crate::surfaces::ToastSurface,
    pub(super) indicator_settings:
        &'a mut crate::surfaces::indicator_settings::IndicatorSettingsSurface,
    pub(super) dialogs: &'a mut crate::surfaces::layout_dialogs::LayoutDialogsSurface,
}

/// The layouts and the market store this cockpit opens with, the drawings an
/// older file left in its layouts already moved to their markets.
pub(super) fn open_layout_store(config: &quantick_stores::config::AppConfig) -> LayoutStore {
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
    ) -> Result<(bool, bool), quantick_stores::StoreError> {
        let key = self.ops().autosave_key((tab, pane), on.is_some());
        let key = key.ok_or_else(|| {
            quantick_stores::StoreError::Refused(
                "the drawing scope is not available for this pane".to_owned(),
            )
        })?;
        self.book
            .drawing_autosave(self.store, &key, on, instant_now())
    }
    /// See [`layout_ops::resolve_alert_target`]; the OS lends the entropy.
    pub(crate) fn resolve_alert_target(
        &mut self,
        selector: quantick_control_handlers::wire::alerts::DrawingSelector,
    ) -> Result<DurableIdentity, quantick_control_handlers::wire::alerts::TargetResolveError> {
        let entropy = |bytes: &mut [u8]| getrandom::fill(bytes).map_err(|_| ());
        let book = self.book;
        layout_ops::resolve_alert_target(self, book, selector, entropy, instant_now())
    }

    fn note_workspace(&mut self, message: String) {
        crate::surfaces::toast::note(self.toast, message, instant_now());
    }

    /// See [`LayoutOps::maintain`].
    pub(super) fn maintain_layouts(&mut self) {
        let book = self.book;
        self.ops().maintain(book);
    }

    /// See [`LayoutOps::flush`].
    pub(super) fn flush_layouts(&mut self) {
        let book = self.book;
        self.ops().flush(book);
    }

    /// The panes lent to [`quantick_ui_model::layout_ops`] at this instant.
    pub(super) fn ops(&mut self) -> LayoutOps<'_, Self> {
        let now = instant_now();
        LayoutOps { panes: self, now }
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
            self.store.market_mut().mark_changed(instant_now());
        }
        Ok(())
    }

    /// See [`LayoutOps::pane_layouts_hook`], on the active tab.
    #[cfg(any(feature = "scenario-harness", test))]
    pub(super) fn apply_pane_layouts_hook(&mut self, names: &str) {
        let tab = self.tabs.active_id();
        for ((tab, side), id) in self.ops().pane_layouts_hook(tab, names) {
            if let Some(tab) = self.tabs.by_id_mut(tab) {
                tab.canvas.set_opening_layout(side, id);
            }
        }
    }

    /// Whether `side` names a pane the tab has built — `Tab::pane` answers
    /// with the flow pane for a context slot that does not exist yet, which
    /// a caller about to switch a pane must not mistake for the flow pane.
    fn pane_is_real(&self, tab: u64, side: PaneSide) -> bool {
        self.tabs.pane_at((tab, side)).is_some()
    }

    /// The market a tab's panes are showing: see `market_settings::shown_market`.
    fn market_of(tab: &crate::shell::Tab) -> (&str, &str) {
        let recording = tab.link.replay.as_ref().map(|_| tab.core.symbol.as_str());
        let live = (tab.core.active.0.as_str(), tab.core.active.1.as_str());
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
        quantick_drawings::desk::carry_roll(&mut panes, store, feed, from, to, instant_now())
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
        self.tabs.addresses()
    }
    fn layout_pane(&self, at: PaneAt) -> Option<LayoutPaneRead<'_, BarConfiguration>> {
        let pane = self.tabs.pane_at(at)?;
        let (id, layout, facts) = (pane.id, &pane.layout, pane.layout_facts());
        let drawings = &pane.drawings;
        Some(LayoutPaneRead {
            id,
            layout,
            facts,
            drawings,
        })
    }
    fn layout_mut(&mut self, at: PaneAt) -> Option<&mut PaneLayout<BarConfiguration>> {
        Some(&mut self.tabs.pane_at_mut(at)?.layout)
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
    fn drawings_mut(&mut self, at: PaneAt) -> Option<&mut quantick_drawings::Drawings<Tool>> {
        Some(&mut self.tabs.pane_at_mut(at)?.drawings)
    }
    fn persist_changed_drawings(&mut self, now: Instant) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::persist_changed(&mut panes, store, now);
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
