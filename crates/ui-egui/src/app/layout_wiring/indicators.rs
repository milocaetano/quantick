//! The indicator half of the layout wiring: the app's panes lent to
//! `quantick_ui_model::indicator_layout`, which decides what an indicator
//! edit, a saved set or a recipe does to every pane showing a layout. The
//! panes are read and written by `quantick_ui_model::tab_layout::Tabs`; here
//! only what reaches app-owned state: the registry, the store, the clock.

use super::LayoutAdapter;
use crate::app::arrangement_host::ArrangementHost;
use quantick_chart::indicator_session::SlotId;
use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::indicator_layout::{IndicatorEdit, IndicatorLayout};
use quantick_ui_model::tab_layout::Tabs;

/// Set the guide through the path shared by the pane menu and control action.
pub(crate) fn set_indicator_mouse_vertical_line(
    app: &mut LayoutAdapter<'_>,
    tab_id: u64,
    pane_id: u64,
    slot: SlotId,
    enabled: bool,
) -> bool {
    app.indicator_layout()
        .set_guide((tab_id, pane_id), slot, enabled)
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
            now: instant_now(),
        }
    }

    /// Apply an owner-validated edit through the same layout and worker ports.
    pub(in crate::app) fn apply_indicator_edit(&mut self, edit: IndicatorEdit) {
        self.indicator_layout().apply(edit);
    }

    /// Apply queued hide flags and styles to the views that now exist.
    ///
    /// A queued hide means "hide this once it is born": views are born
    /// visible, so applying it is a toggle. Whoever queues one dequeues it
    /// again on the matching unhide.
    pub(in crate::app) fn apply_pending_indicator_state(&mut self) {
        (self.indicators.registry).apply_pending(&mut Tabs(&mut *self.tabs));
    }

    /// An indicator edit happened on a pane. The mirror that made it has
    /// already written the layout; this starts the save clock for edits
    /// that reach the layout by no other path.
    #[cfg(test)]
    pub(in crate::app) fn note_indicator_edit_at(
        &mut self,
        _tab: u64,
        _side: crate::pane::PaneSide,
    ) {
        self.store.mark_changed(instant_now());
    }
}
