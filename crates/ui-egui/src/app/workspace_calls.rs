//! The window fields the workspace calls span, built by `QuantickApp::workspace_calls`
//! and lent to the control plane through `WorkspaceLender` and each family's blanket host.
//! Most families convert these calls into `shell-runtime`'s workspace owners; what
//! stays here is the frame settlement's host, the market tab lend, the rail magnet,
//! the drawing preset bank, and the book's upkeep and row commands, run as the
//! trader's hand.

use quantick_shell_runtime::metrics::instant_now;
use quantick_ui_model::layout_ops::LayoutPanes as _;

use quantick_control_handlers::annotate::AnnotateOwner;
use quantick_control_handlers::appearance::AppearancePort;
use quantick_control_handlers::canvas::owner::CanvasOwner;
use quantick_control_handlers::chart_settings::ChartStyleOwner;
use quantick_control_handlers::desk::DeskOwner;
use quantick_control_handlers::market_palette::MarketPaletteOwner;
use quantick_control_handlers::orderflow_settings::OrderflowSettingsOwner;
use quantick_control_handlers::window_act::WindowOwner;
use quantick_control_handlers::workspace_book::{self as ops, WorkspaceOwner};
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
    type Calls<'a> = WorkspaceCalls<'a>;
    fn calls(&mut self) -> WorkspaceCalls<'_> {
        let mut calls = self.workspace_calls();
        calls.runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        calls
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
    /// The bank of saved drawing defaults and named presets.
    pub(crate) fn drawing_presets(self) -> &'a mut quantick_drawings::presets::PresetStore {
        &mut self.drawings.presets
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

/// `settings.open`, the `desk.*` calls, the Settings rows and the REC
/// control land on the workspace owners (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn DeskOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

/// The menu's surface acts land on the workspace owners
/// (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn WindowOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

/// The `canvas.*` calls land on the workspace owners
/// (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn CanvasOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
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

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn WorkspaceOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn AnnotateOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn OrderflowSettingsOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

/// `appearance.apply` lands on the workspace owners
/// (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn AppearancePort + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

/// The chart look's calls land on the workspace owners
/// (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn ChartStyleOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}

impl<'a> From<WorkspaceCalls<'a>> for &'a mut dyn quantick_drawings::PresetHost {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        calls.drawing_presets()
    }
}

impl quantick_control_wire::drawing_magnet::RailMagnetPort for WorkspaceCalls<'_> {
    fn switch_rail_magnet(&mut self, on: bool) -> bool {
        self.surfaces.toolrail.model_state.switch_rail_magnet(on)
    }
}

impl<'a> quantick_control_handlers::market_tab::MarketTabOwner<'a> for WorkspaceCalls<'a> {
    fn lend_tab(self, index: usize) -> Option<quantick_control_handlers::market_tab::LentTab<'a>> {
        self.tabs_mut().lend_tab(index)
    }
    fn carry_market_drawings(&mut self, feed_id: &str, from: &str, to: &str) -> usize {
        self.layout().carry_market_drawings(feed_id, from, to)
    }
}

/// The palette's list, catalog and tab moves land on the workspace owners
/// (`quantick_shell_runtime::workspace_owners`).
impl<'a> From<WorkspaceCalls<'a>> for Box<dyn MarketPaletteOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        Box::new(calls.owners())
    }
}
