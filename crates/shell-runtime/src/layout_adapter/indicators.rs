//! The indicator half of the layout adapter: the shell's panes lent to
//! `quantick_ui_model::indicator_layout`, which decides what an indicator
//! edit, a saved set or a recipe does to every pane showing a layout. The
//! panes are read and written by `quantick_ui_model::tab_layout::Tabs`; here
//! only what reaches shell-owned state: the registry, the store, the clock.

use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::indicator_layout::{IndicatorEdit, IndicatorLayout};
use quantick_ui_model::tab_layout::Tabs;
use quantick_workspace::arrangement::Arrangement;

use super::{LayoutAdapter, LayoutChrome};
use crate::metrics::instant_now;

impl<S: TabShell + 'static, C: LayoutChrome<S>> LayoutAdapter<'_, S, C> {
    /// The panes lent with the registry, the layouts and the script library.
    pub fn indicator_layout(&mut self) -> IndicatorLayout<'_, Tabs<&mut Arrangement<Tab<S>>>> {
        IndicatorLayout {
            panes: Tabs(&mut *self.tabs),
            registry: &mut self.indicators.registry,
            store: &mut *self.store,
            library: &self.indicators.script_library,
            orders: &mut self.indicators.input_orders,
            now: instant_now(),
        }
    }

    /// Apply an owner-validated edit through the same layout and worker ports.
    pub fn apply_indicator_edit(&mut self, edit: IndicatorEdit) {
        self.indicator_layout().apply(edit);
    }

    /// Apply queued hide flags and styles to the views that now exist.
    ///
    /// A queued hide means "hide this once it is born": views are born
    /// visible, so applying it is a toggle. Whoever queues one dequeues it
    /// again on the matching unhide.
    pub fn apply_pending_indicator_state(&mut self) {
        (self.indicators.registry).apply_pending(&mut Tabs(&mut *self.tabs));
    }
}
