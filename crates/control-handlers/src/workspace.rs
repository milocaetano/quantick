//! Workspace, tab, layout, and focus projection.
//!
//! The window lends what only it holds through [`WorkspaceScopePort`] — its
//! market windows, clock offset, history settings, workspace book and layout
//! strip — and each tab, through [`OpenTabs`], answers its own canvas and
//! panes as a [`WorkspaceScopeTab`]. What is decided here: which tab and
//! pane read as active, visible and focused, where each tab sits among the
//! market windows, which workspace and colour a tab row joins, and how the
//! history reach reads in both its frozen v1 vocabulary and its target.

use crate::tabs::OpenTabs;
use crate::wire::workspace::{
    CanvasView, LayoutTabSnapshot, MODULE_ID, SCHEMA_VERSION, SCOPE_ID,
    SPLIT_FRACTION_DECIMAL_PLACES, WorkspacePane, WorkspaceSnapshot, WorkspaceTab,
};
use quantick_control::{
    id::{ModuleId, SnapshotScopeId},
    registry::ModuleDescriptor,
    wire::WireU64,
};
use quantick_control_host::{
    projection::{CaptureContext, ProjectionRegistry, ProjectionRegistryError},
    wire::{CanvasLayoutDto, PaneSideDto, canonical_f32, wire_usize},
};
use quantick_engine::civil::TzOffset;
use quantick_session::HistorySettings;
use quantick_sources::history_reach::HistoryReach;
use quantick_stores::workspaces::WorkspaceBookStore;

use crate::market_windows::WindowsSnapshot;

/// What the window alone holds for the workspace scope.
pub struct WorkspaceWindowReading<'a> {
    pub windows: WindowsSnapshot,
    pub timezone: TzOffset,
    pub save_on_exit: bool,
    pub performance_readings_visible: bool,
    /// The window's standing history choice: how far one *load older*
    /// press reaches, the span a by-sessions reach last measured, and the
    /// progressive and lead-in switches.
    pub history: &'a HistorySettings,
    pub replay_day_before: bool,
    pub book: &'a WorkspaceBookStore,
    /// The layout strip as the focused pane reads it.
    pub layouts: Vec<LayoutTabSnapshot>,
}

/// One chart pane as the workspace scope reads it.
pub struct WorkspacePaneRead {
    pub pane_id: u64,
    pub side: PaneSideDto,
    /// The pane's address: `0` the flow chart, `1..` the context stack.
    pub index: usize,
    /// Whether the tab's layout draws it.
    pub drawn: bool,
    pub collapsed: bool,
}

/// One tab's canvas and panes as the workspace scope reads them.
pub struct WorkspaceTabReading<'a> {
    pub label: &'a str,
    pub feed_id: &'a str,
    pub symbol: &'a str,
    pub layout: CanvasLayoutDto,
    pub focused_side: PaneSideDto,
    /// The focused pane's address, as [`WorkspacePaneRead::index`].
    pub focused_index: usize,
    pub split_fraction: f32,
    /// The context and flow folds.
    pub folds: (bool, bool),
    pub canvas: CanvasView,
}

/// One tab as the workspace scope reads it.
pub trait WorkspaceScopeTab {
    /// The tab's canvas.
    fn workspace_reading(&self) -> WorkspaceTabReading<'_>;
    /// Hand `visit` the tab's panes in its order, as one sized iterator so
    /// the row's list is allocated to fit.
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = WorkspacePaneRead>));
    /// Whether a *load older* run is paging on this tab.
    fn history_reach_running(&self) -> bool;
}

/// What only the window holds for the workspace scope. Its tabs come through
/// [`OpenTabs`], each read as a [`WorkspaceScopeTab`].
pub trait WorkspaceScopePort {
    fn workspace_window(&self) -> WorkspaceWindowReading<'_>;
    /// The strip layout pane `index` of tab `tab_id` shows, which only the
    /// window's layout store knows.
    fn pane_layout_id(&self, tab_id: u64, index: usize) -> u64;
}

/// Dock the workspace module and its summary scope.
///
/// # Errors
/// A module or scope already docked.
pub fn register<H>(registry: &mut ProjectionRegistry<H>) -> Result<(), ProjectionRegistryError>
where
    H: WorkspaceScopePort + OpenTabs<Tab: WorkspaceScopeTab> + ?Sized + 'static,
{
    let module_id = ModuleId::new(MODULE_ID).expect("static module ID is valid");
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Workspace".to_owned(),
            description: "Open tabs, pane layout, and current focus.".to_owned(),
        },
        snapshot::<H>,
    )?;
    registry.register_scope(
        SnapshotScopeId::new(SCOPE_ID).expect("static scope ID is valid"),
        module_id,
        SCHEMA_VERSION,
        "Workspace summary",
        "Reports every tab and pane with stable IDs, visibility, and focus.",
        &["observe", "observe.workspace", "observe.market"],
        project::<H>,
    )
}

fn project<H: WorkspaceScopePort + OpenTabs<Tab: WorkspaceScopeTab> + ?Sized>(
    host: &H,
    _context: CaptureContext,
) -> WorkspaceSnapshot {
    snapshot(host)
}

/// The workspace as the window shows it now.
pub fn snapshot<H>(host: &H) -> WorkspaceSnapshot
where
    H: WorkspaceScopePort + OpenTabs<Tab: WorkspaceScopeTab> + ?Sized,
{
    let window = host.workspace_window();
    let history = window.history;
    let active_index = host.active_tab_index();
    let active_tab = host.open_tab(active_index);
    // Sized up front: a filtered walk would grow the list a step at a time
    // on every capture.
    let mut tabs = Vec::with_capacity(host.tab_count());
    tabs.extend((0..host.tab_count()).filter_map(|index| {
        let tab = host.open_tab(index)?;
        let active = index == active_index;
        Some(tab_row(
            host,
            &window,
            (index, host.tab_id_at(index)),
            active,
            tab,
        ))
    }));
    WorkspaceSnapshot {
        focused_window_id: window.windows.focused_window_id,
        active_tab_index: wire_usize(active_index),
        active_tab_id: WireU64::new(active_tab.map_or(0, |_| host.tab_id_at(active_index))),
        timezone_offset_minutes: window.timezone.minutes(),
        timezone_label: window.timezone.label(),
        workspaces: crate::workspace_book::colour_rows(window.book.book()),
        save_on_exit: window.save_on_exit,
        auto_save: window.book.autosave(),
        performance_readings_visible: window.performance_readings_visible,
        progressive_venue_history: history.progressive_history,
        // The frozen v1 field keeps its own vocabulary; the target itself
        // reads in `history_target`.
        history_reach: (history.history_reach.legacy_token())
            .unwrap_or_default()
            .to_owned(),
        history_target: history.history_reach.token(),
        history_reach_span_minutes: WireU64::new(match history.history_reach {
            HistoryReach::Hours(hours) => u64::from(hours) * 60,
            HistoryReach::Sessions(_) => history.history_reach_span_minutes.into(),
        }),
        history_reach_running: active_tab.is_some_and(WorkspaceScopeTab::history_reach_running),
        venue_lead_in: history.venue_lead_in,
        replay_day_before: window.replay_day_before,
        tabs,
        layouts: window.layouts,
        windows: window.windows.windows,
    }
}

/// One tab's row: its panes' flags, its place among the market windows, and
/// the workspace it belongs to with that workspace's colour.
fn tab_row<H: WorkspaceScopePort + OpenTabs<Tab: WorkspaceScopeTab> + ?Sized>(
    host: &H,
    window: &WorkspaceWindowReading<'_>,
    (index, tab_id): (usize, u64),
    active: bool,
    lent: &H::Tab,
) -> WorkspaceTab {
    let tab = lent.workspace_reading();
    let mut panes = Vec::new();
    lent.visit_panes(&mut |all| {
        panes = all
            .map(|pane| WorkspacePane {
                pane_id: WireU64::new(pane.pane_id),
                side: pane.side,
                pane_index: wire_usize(pane.index),
                layout_id: WireU64::new(host.pane_layout_id(tab_id, pane.index)),
                visible: active && pane.drawn,
                collapsed: pane.collapsed,
                focused: active && pane.index == tab.focused_index,
            })
            .collect();
    });
    let (window_id, window_index, selected_in_window) =
        window.windows.tab_location(WireU64::new(tab_id));
    let (workspace, modified) = window.book.tab_row(tab_id);
    WorkspaceTab {
        window_id,
        window_index,
        selected_in_window,
        index: wire_usize(index),
        tab_id: WireU64::new(tab_id),
        label: tab.label.to_owned(),
        feed_id: tab.feed_id.to_owned(),
        symbol: tab.symbol.to_owned(),
        active,
        layout: tab.layout,
        focused_pane: tab.focused_side,
        split_fraction: canonical_f32(tab.split_fraction, SPLIT_FRACTION_DECIMAL_PLACES)
            .expect("the pane split fraction is finite"),
        context_collapsed: tab.folds.0,
        flow_collapsed: tab.folds.1,
        panes,
        venue: host.config().feed_name(tab.feed_id).to_string(),
        workspace,
        modified,
        workspace_colour: window.book.book().tab_colour(tab_id).map(Into::into),
        canvas: Some(tab.canvas),
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
