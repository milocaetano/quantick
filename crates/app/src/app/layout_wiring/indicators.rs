//! The indicator half of the layout wiring: the app's panes lent to
//! `quantick_ui_model::indicator_layout`, which decides what an indicator
//! edit, a saved set or a recipe does to every pane showing a layout. Here
//! only what reaches app-owned state: the tabs, the worker threads, the clock.

use super::LayoutAdapter;
use super::TabSlot;
use crate::app::arrangement_host::ArrangementHost;
use crate::indicator_worker::{IndicatorCommand, SlotId};
use crate::indicators::IndicatorViews;
use crate::pane::{ChartPane, PaneSide};
use quantick_stores::indicator_state::SavedIndicator;
use quantick_ui_model::indicator_layout::{
    self as owner, IndicatorEdit, IndicatorLayout, IndicatorPanes, PaneAt, PaneRead, PaneReads,
};
use quantick_workspace::lifetime::WorkspaceId;
use std::ops::{Deref, DerefMut};
use std::time::Instant;

/// The tabs, shared or exclusive, as the indicator layout sync reads them.
pub(in crate::app) struct Tabs<H>(pub(in crate::app) H);

impl<H: Deref<Target = ArrangementHost>> PaneReads for Tabs<H> {
    fn workspace(&self) -> WorkspaceId {
        self.0.owner()
    }
    fn addresses(&self) -> Vec<PaneAt> {
        let tabs = self.0.iter_with_ids();
        let panes = tabs.flat_map(|(id, tab)| tab.panes().map(move |(_, side)| (id, side)));
        panes.collect()
    }
    fn pane(&self, (tab, side): PaneAt) -> Option<PaneRead<'_>> {
        let pane = self.0.by_id(tab)?.pane_at(side.index())?;
        Some(PaneRead {
            id: pane.id,
            shows: pane.layout.view.layout(),
            named: pane.layout_id(),
            views: &pane.indicators,
        })
    }
}

impl<H: DerefMut<Target = ArrangementHost>> IndicatorPanes for Tabs<H> {
    type Pane = ChartPane;
    fn host(&mut self, (tab, side): PaneAt) -> Option<&mut ChartPane> {
        self.0.by_id_mut(tab)?.pane_at_mut(side.index())
    }
    fn views_mut(&mut self, at: PaneAt) -> Option<&mut IndicatorViews> {
        self.host(at).map(|pane| &mut pane.indicators)
    }
    fn send(&mut self, at: PaneAt, command: IndicatorCommand) {
        if let Some(pane) = self.host(at) {
            pane.indicator_worker.send(command);
        }
    }
}

/// Read the same durable values materialization uses, never a live preview.
pub(in crate::app) fn saved_inputs(
    tabs: &ArrangementHost,
    indicators: &super::super::indicator_manager::IndicatorState,
    store: &crate::workspace_store::LayoutStore,
    target: TabSlot,
) -> Option<Vec<quantick_indicators::InputValue>> {
    owner::saved_inputs(&Tabs(tabs), &indicators.registry, store, target)
}

/// Set the guide through the path shared by the pane menu and control action.
pub(crate) fn set_indicator_mouse_vertical_line(
    app: &mut LayoutAdapter<'_>,
    tab_id: u64,
    pane_id: u64,
    slot: SlotId,
    enabled: bool,
) -> bool {
    (app.indicator_layout()).set_guide((tab_id, pane_id), slot, enabled)
}

impl LayoutAdapter<'_> {
    /// The panes lent with the registry, the layouts and the script library.
    pub(in crate::app) fn indicator_layout(
        &mut self,
    ) -> IndicatorLayout<'_, Tabs<&mut ArrangementHost>> {
        IndicatorLayout {
            panes: Tabs(&mut *self.tabs),
            registry: &mut self.indicators.registry,
            store: &mut *self.store,
            library: &self.indicators.script_library,
            now: Instant::now(),
        }
    }

    /// Apply an owner-validated edit through the same layout and worker ports.
    pub(in crate::app) fn apply_indicator_edit(&mut self, edit: IndicatorEdit) {
        self.indicator_layout().apply(edit);
    }

    /// See [`IndicatorLayout::remove_layout_indicators`].
    pub(super) fn remove_layout_indicators_at(&mut self, tab: u64, side: PaneSide) {
        self.indicator_layout()
            .remove_layout_indicators((tab, side));
    }

    /// See [`IndicatorLayout::materialise`].
    pub(in crate::app) fn materialize_indicators_at(
        &mut self,
        tab: u64,
        side: PaneSide,
        set: &[SavedIndicator],
    ) {
        self.indicator_layout().materialise((tab, side), set);
    }

    /// See [`IndicatorLayout::show`].
    pub(in crate::app) fn show_pane_indicators(
        &mut self,
        tab: u64,
        side: PaneSide,
        set: &[SavedIndicator],
    ) {
        self.indicator_layout().show((tab, side), set);
    }

    /// Each pane named shows its set, in whichever tab it stands.
    pub(in crate::app) fn show_sets(&mut self, sets: Vec<(u64, Vec<SavedIndicator>)>) {
        for (pane, set) in sets {
            if let Some((tab, side)) = self.pane_address(pane) {
                self.show_pane_indicators(tab, side, &set);
            }
        }
    }

    /// Apply queued hide flags and styles to the views that now exist.
    ///
    /// A queued hide means "hide this once it is born": views are born
    /// visible, so applying it is a toggle. Whoever queues one dequeues it
    /// again on the matching unhide.
    pub(in crate::app) fn apply_pending_indicator_state(&mut self) {
        self.indicators.registry.apply_pending(
            &mut super::super::indicator_operations::IndicatorViewAdapter(self.tabs),
        );
    }

    /// An indicator edit happened on a pane. The mirror that made it has
    /// already written the layout; this starts the save clock for edits
    /// that reach the layout by no other path.
    #[cfg(test)]
    pub(in crate::app) fn note_indicator_edit_at(&mut self, _tab: u64, _side: PaneSide) {
        self.mark_layouts_dirty();
    }
}
