//! The window fields the workspace calls span, built by `QuantickApp::workspace_calls`.
//! The control plane is lent their bound `shell-runtime` workspace owners
//! through `WorkspaceLender`, and each family's blanket host converts those;
//! what stays here is the frame settlement's host, and the book's upkeep and
//! row commands, run as the trader's hand.

use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::layout_ops::LayoutPanes as _;

use quantick_control_handlers::workspace_book as ops;
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_shell_runtime::layer_wiring::LayerWiring;
use quantick_workspace::book_upkeep;
use quantick_workspace::workspace_commit::DeskWrite;

use crate::shell::EguiShell;

use super::arrangement_adapter::ArrangementLender;
use super::layout_wiring::LayoutAdapter;
use super::workspace_runtime::{WindowPresentation, WorkspaceRuntime};

/// The surface-free owners over the window's workspace, lending its
/// arrangement chrome; their owner is `shell-runtime`.
pub(crate) type WorkspaceOwners<'a> = quantick_shell_runtime::workspace_owners::WorkspaceOwners<
    'a,
    crate::shell::EguiShell,
    ArrangementLender<'a>,
>;

/// The window's fields the workspace calls reach, borrowed apart.
pub(crate) struct WorkspaceCalls<'a> {
    pub(super) runtime: &'a mut WorkspaceRuntime,
    pub(super) presentation: &'a WindowPresentation,
    pub(super) chrome: &'a mut super::chrome::ChromeState,
    pub(super) pane_ids: &'a mut crate::canvas_layout::PaneIdAllocator,
    pub(super) config: &'a mut quantick_stores::config::AppConfig,
    pub(super) added_symbols: &'a mut quantick_stores::symbols_file::AddedSymbols,
    pub(super) control: &'a mut super::control_host::ControlState,
    pub(super) surfaces: &'a mut crate::surfaces::Surfaces,
    pub(super) health: &'a mut quantick_shell_runtime::health::HealthCounters,
    pub(super) drawings: &'a mut super::drawing_controller::DrawingController,
    pub(super) audio: &'a mut super::replay_and_history::AlertState,
}

/// The window's write lend, over the workspace it shows: each family that
/// writes is a blanket host over it, declared through `lent_host!` (lend.rs).
impl quantick_control_handlers::lend::WorkspaceLender for super::ControlWindow {
    type Calls<'a> = WorkspaceOwners<'a>;
    fn calls(&mut self) -> WorkspaceOwners<'_> {
        self.workspace_calls().owners()
    }
}

impl<'a> WorkspaceCalls<'a> {
    /// The same owners with the runtime bound to this window's view, as the
    /// launch phase and the harness hooks take them.
    pub(super) fn bound(mut self) -> Self {
        self.runtime = self.runtime.bound_mut(&self.presentation.binding);
        self
    }
    pub(super) fn into_wiring(self) -> super::indicator_wiring::IndicatorWiring<'a> {
        super::indicator_wiring::IndicatorWiring {
            runtime: self.runtime,
            surfaces: self.surfaces,
            #[cfg(any(feature = "scenario-harness", test))]
            harness: &mut self.chrome.harness,
        }
    }
    /// The indicator owners reborrowed, for a call that keeps the lent calls.
    pub(super) fn wiring(&mut self) -> super::indicator_wiring::IndicatorWiring<'_> {
        super::indicator_wiring::IndicatorWiring {
            runtime: &mut *self.runtime,
            surfaces: &mut *self.surfaces,
            #[cfg(any(feature = "scenario-harness", test))]
            harness: &mut self.chrome.harness,
        }
    }
    /// The chart-layer owner.
    pub(crate) fn layers(self) -> LayerWiring<'a, EguiShell> {
        LayerWiring::of(self.runtime, &mut self.surfaces.chart_settings.model_state)
    }
    /// The tabs-and-panes write view over the bound workspace: the tab or
    /// pane an action targets.
    pub(crate) fn tabs_mut(self) -> super::control_host::TabsMut<'a> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        let reach = &mut runtime.history.history_reach;
        super::control_host::TabsMut::new(&mut runtime.tabs, &*self.config, reach)
    }
    pub(crate) fn layout(&mut self) -> LayoutAdapter<'_> {
        let runtime = self.runtime.bound_mut(&self.presentation.binding);
        super::layout_adapter(runtime, self.surfaces)
    }

    /// Run one desk write over the live window; `true` once it reached the disk.
    pub(super) fn commit_desk(&mut self, write: DeskWrite) -> bool {
        self.owners_mut().commit_desk(write)
    }

    /// What the frame owes the book, once its panes are built and seeded; with
    /// autosave on, the quiet edits are written through.
    pub(super) fn maintain(&mut self) {
        self.layout().ops().own_copies();
        let upkeep = book_upkeep::maintain(&mut self.owners_mut(), instant_now());
        self.runtime.workspace.files.book().save_upkeep(upkeep.save);
        let due = upkeep.write_through;
        if !due.is_empty() {
            self.as_hand(|calls, to| ops::write_through(&mut calls.owners_mut(), to, &due));
        }
    }

    /// Run `act` journaled as the trader's hand, toasting each note it answers.
    pub(super) fn as_hand<I: IntoIterator<Item = String>>(
        &mut self,
        act: impl FnOnce(&mut Self, ops::Journal<'_, super::control_host::ControlAccess>) -> I,
    ) {
        let mut access = self.control.control_access.take();
        let hand = access.as_mut().and_then(|access| access.hand_actor());
        let notes = act(self, access.as_mut().zip(hand.as_ref()));
        self.control.control_access = access;
        for message in notes {
            crate::surfaces::toast::note(&mut self.surfaces.toast, message, instant_now());
        }
    }

    /// Carry out what a workspace row or the toolbar asked for, on what the
    /// active tab shows now, journaled as the trader's hand.
    pub(super) fn apply_workspace_command(&mut self, command: WorkspaceCommand) {
        let tab = self.runtime.tabs.active_id();
        book_upkeep::watch_tab(&mut self.owners_mut(), tab, instant_now());
        let symbol = self.runtime.active_tab().core.symbol.clone();
        let mut menu = std::mem::take(&mut self.chrome.window_menu.tab_workspace);
        self.as_hand(|calls, to| {
            let owners = &mut calls.owners_mut();
            ops::apply_row_command(owners, to, &mut menu, tab, &symbol, command)
        });
        self.chrome.window_menu.tab_workspace = menu;
    }
}

impl quantick_ui_model::frame_settlement::Host for WorkspaceCalls<'_> {
    fn switch_market(&mut self) -> bool {
        let tab = self.runtime.active_tab_mut();
        tab.maybe_switch_feed(self.config).selection_changed()
    }
    fn apply_spec(&mut self) {
        self.runtime
            .bound_mut(&self.presentation.binding)
            .active_tab_mut()
            .apply_spec_changes();
    }
    fn follow_market(&mut self) {
        self.layout().follow_market_changes(instant_now());
    }
    fn open_tabs(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn pending_layout(&mut self, index: usize) {
        let id = self.runtime.tabs.id_at(index);
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.apply_pending_layout(id, self.config, &self.runtime.style, self.pane_ids);
    }
    fn maintain_layouts(&mut self) {
        self.layout().maintain_layouts();
    }
    fn maintain_workspaces(&mut self) {
        self.maintain();
    }
}
