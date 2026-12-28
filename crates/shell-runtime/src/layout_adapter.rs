//! How the shell keeps every pane equal to *its* layout
//! ([`quantick_workspace::layout_document`]): the layout operations the strip,
//! the menu, the keyboard and the control plane all call. Which pane shows
//! which layout is `quantick_ui_model::layout_ops`'s; how an indicator edit
//! reaches every pane on a layout is `quantick_ui_model::indicator_layout`'s;
//! the drawings a market keeps are `quantick_drawings::desk`'s, over the panes
//! [`desk`] lends. This adapter borrows only layout-related ports, reads the
//! wall clock and the OS entropy, and executes their ordered effects; the
//! window's painted surfaces are reached through [`LayoutChrome`].

use std::time::Instant;

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_handlers::layout::{
    LayoutOwner, LayoutTab, OPEN_STRIP_CAPABILITY_ID, OpenLayoutStripInput,
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_drawings::{DrawingTool, retarget_layout};
use quantick_session::prompt::Prompt;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_stores::indicator_state::SavedIndicator;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::indicator_layout::PaneAt;
use quantick_ui_model::indicator_manager::IndicatorManager;
use quantick_ui_model::layout_dialogs::{Effects, Intent};
use quantick_ui_model::layout_ops::{self, LayoutOps, LayoutPaneRead, LayoutPanes};
use quantick_ui_model::tab_layout::{LayoutRead, PaneByAddress as _, layout_pane, marks_of};
use quantick_workspace::arrangement::Arrangement;
use quantick_workspace::drawing_identity::DurableDrawingRef;
use quantick_workspace::layout_document::{LayoutBook, LayoutError, LayoutId};
use quantick_workspace::layout_store::LayoutStore;
use quantick_workspace::market_settings::DrawingKey;
use quantick_workspace::pane_layout::PaneLayout;

use crate::metrics::instant_now;

mod desk;
mod indicators;
mod strip;

/// The window's painted surfaces a layout gesture reaches, lent by the shell
/// that paints them. Called on gestures, never per frame.
pub trait LayoutChrome<S: TabShell> {
    /// Tell the trader `message` (the toast).
    fn note(&mut self, message: String, now: Instant);
    /// A context chart moved from slot `from` to slot `to` on tab `tab`: the
    /// indicator settings dialog follows it.
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize);
    /// The pane at `(tab, side)` is about to lose its drawings: the inline
    /// text editor on it commits to the set going out, and the inspector's
    /// undo baseline on it is dropped.
    fn leave_inline_edit(&mut self, tabs: &mut Arrangement<Tab<S>>, tab: u64, side: PaneSide);
    /// Run `intent` through the layout dialogs (rename box and delete
    /// confirmation); what they ask of the host.
    fn layout_dialog(&mut self, intent: Intent) -> Effects;
}

/// `layout.strip.open`: `Alt+0`.
#[must_use]
pub fn open_strip_call() -> Invoke {
    Invoke::new(
        CommandId::new(OPEN_STRIP_CAPABILITY_ID),
        &OpenLayoutStripInput {},
    )
}

/// A borrowed chrome lends the same surfaces, so an adapter can lend its own
/// chrome to a layout adapter it builds for one call.
impl<S: TabShell, T: LayoutChrome<S> + ?Sized> LayoutChrome<S> for &mut T {
    fn note(&mut self, message: String, now: Instant) {
        (**self).note(message, now);
    }
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize) {
        (**self).context_pane_moved(tab, from, to);
    }
    fn leave_inline_edit(&mut self, tabs: &mut Arrangement<Tab<S>>, tab: u64, side: PaneSide) {
        (**self).leave_inline_edit(tabs, tab, side);
    }
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        (**self).layout_dialog(intent)
    }
}

/// Layout shell ports. No application root or unrelated workspace/surface
/// state is reachable; the window's chrome is `chrome`.
pub struct LayoutAdapter<'a, S: TabShell + 'static, C: LayoutChrome<S>> {
    pub tabs: &'a mut Arrangement<Tab<S>>,
    pub active: usize,
    pub indicators: &'a mut IndicatorManager,
    pub store: &'a mut LayoutStore,
    pub book: &'a WorkspaceBookStore,
    pub chrome: C,
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> LayoutAdapter<'_, S, C> {
    pub fn reads(&self) -> LayoutRead<'_, S> {
        let (tabs, store) = (&*self.tabs, &*self.store);
        LayoutRead { tabs, store }
    }

    pub fn drawing_autosave(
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
    pub fn resolve_alert_target(
        &mut self,
        selector: quantick_control_wire::alerts::DrawingSelector,
    ) -> Result<DurableDrawingRef, quantick_control_wire::alerts::TargetResolveError> {
        let entropy = |bytes: &mut [u8]| getrandom::fill(bytes).map_err(|_| ());
        let book = self.book;
        layout_ops::resolve_alert_target(self, book, selector, entropy, instant_now())
    }

    fn note_workspace(&mut self, message: String) {
        self.chrome.note(message, instant_now());
    }

    /// See [`LayoutOps::maintain`].
    pub fn maintain_layouts(&mut self) {
        let book = self.book;
        self.ops().maintain(book);
    }

    /// See [`LayoutOps::flush`].
    pub fn flush_layouts(&mut self) {
        let book = self.book;
        self.ops().flush(book);
    }

    /// The panes lent to [`quantick_ui_model::layout_ops`] at this instant.
    pub fn ops(&mut self) -> LayoutOps<'_, Self> {
        let now = instant_now();
        LayoutOps { panes: self, now }
    }

    /// Switch the focused pane of the active tab — what the strip,
    /// `window menu > Workspace > Layouts` and `Alt+N` do.
    pub fn switch_layout(&mut self, id: LayoutId) -> Result<bool, LayoutError> {
        let at = self.focused_at();
        self.ops().switch(at, id)
    }

    /// What the confirmation of the delete waiting on `id` asks; a layout that
    /// is gone answers it with no.
    pub fn layout_delete_prompt(&mut self, id: LayoutId) -> Option<Prompt> {
        let prompt = layout_ops::delete_prompt(self, id);
        if prompt.is_none() {
            self.answer_layout_delete(false);
        }
        prompt
    }

    /// The trader's answer to the delete confirmation.
    pub fn answer_layout_delete(&mut self, yes: bool) {
        if yes {
            self.confirm_layout_delete();
        } else {
            self.chrome.layout_dialog(Intent::AnswerDelete(false));
        }
    }

    /// `layout.tab.switch` to the layout at strip position `index`: `Alt+N`.
    pub fn switch_call_at(&self, index: usize) -> Result<Invoke, LayoutError> {
        let id = self.store.book().at(index).ok_or(LayoutError::Unknown)?.id;
        Ok(quantick_control_wire::workspace::switch_layout(id.0))
    }

    /// Delete a layout. Every pane showing it moves to its left neighbour
    /// first, its marks only once it is gone: a refusal midway moves none.
    pub fn delete_layout(&mut self, id: LayoutId) -> Result<(), LayoutError> {
        let to = self.ops().delete(id)?;
        let panes = self.tabs.iter_mut().flat_map(|tab| tab.panes_mut());
        let settings = self.store.market_mut().settings_mut();
        if retarget_layout(settings, id, to, panes.map(marks_of)) {
            self.store.market_mut().mark_changed(instant_now());
        }
        Ok(())
    }

    /// See [`LayoutOps::pane_layouts_hook`], on the active tab.
    #[cfg(any(feature = "harness", feature = "test-support", test))]
    pub fn apply_pane_layouts_hook(&mut self, names: &str) {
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

    /// The panes lent to `quantick_drawings::desk`, and the store beside them.
    fn desk(&mut self) -> (desk::DeskPort<'_, S, C>, &mut LayoutStore) {
        let (tabs, book, chrome) = (&mut *self.tabs, self.book, &mut self.chrome);
        (desk::DeskPort { tabs, book, chrome }, &mut *self.store)
    }

    /// See `quantick_drawings::desk::carry_roll`.
    pub fn carry_market_drawings(&mut self, feed: &str, from: &str, to: &str) -> usize {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::carry_roll(&mut panes, store, feed, from, to, instant_now())
    }
}

/// The shell's panes lent to [`quantick_ui_model::layout_ops`]: the tabs, the
/// indicator workers, the drawing desk and the workspace book.
impl<S: TabShell + 'static, C: LayoutChrome<S>> LayoutPanes for LayoutAdapter<'_, S, C> {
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
        self.tabs.pane_at(at).map(layout_pane)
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
    fn drawings_mut(
        &mut self,
        at: PaneAt,
    ) -> Option<&mut quantick_drawings::Drawings<DrawingTool>> {
        Some(&mut self.tabs.pane_at_mut(at)?.drawings)
    }
    fn persist_changed_drawings(&mut self, now: Instant) {
        let (mut panes, store) = self.desk();
        quantick_drawings::desk::persist_changed(&mut panes, store, now);
    }
}

/// The owner the control plane's layout calls write through, lent to the
/// `Layouts` family.
impl<S: TabShell + 'static, C: LayoutChrome<S>> LayoutOwner for LayoutAdapter<'_, S, C> {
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

    fn open_layout_strip(&mut self) -> bool {
        let asked = Intent::OpenStrip(self.focused_at());
        self.chrome.layout_dialog(asked) != Effects::None
    }

    /// Move a context chart within a tab's stack, and move everything keyed
    /// by its position with it.
    ///
    /// The slot bookkeeping (`slot_kinds`, the operator's slots, the pending
    /// hides and styles) names a context chart by its slot. A move that left it
    /// behind would have the layout address the wrong pane's slots. The drawings
    /// travel with the pane: their key names its role, not its place. The one
    /// door for `window menu > Workspace > Move chart` and the control
    /// plane, so neither can forget the second half.
    fn move_context_pane(&mut self, tab_id: u64, from: usize, to: usize) -> bool {
        let Some(tab) = self.tabs.by_id_mut(tab_id) else {
            return false;
        };
        if !tab.move_context_pane(tab_id, from, to) {
            return false;
        }
        self.indicators.registry.move_context_pane(tab_id, from, to);
        self.chrome.context_pane_moved(tab_id, from, to);
        true
    }
    fn layout_tab(&mut self, index: usize) -> Option<&mut dyn LayoutTab> {
        Some(self.tabs.get_mut(index)?)
    }
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> quantick_control_handlers::TabDirectory
    for LayoutAdapter<'_, S, C>
{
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

#[cfg(test)]
#[path = "layout_adapter_tests.rs"]
mod layout_adapter_tests;
