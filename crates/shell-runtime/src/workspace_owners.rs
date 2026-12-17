//! The owners over the workspace runtime that paint nothing: the tab
//! directory, the annotate tier's tabs and panes, the order-flow panel's
//! seat, and the book's upkeep reading a tab into a recipe and putting one
//! back. They reach the window only through its chrome ports
//! ([`LayoutChrome`], [`ArrangementChrome`]); the window lends them and
//! converts its calls into these owners.

use quantick_chart_interaction::pane::PaneSide as ChartSide;
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::annotate::{
    AnnotateOwner, AnnotatedPane, PaneSide, annotated_side, pane_side,
};
use quantick_control_handlers::orderflow_settings::{OrderflowSettingsOwner, PanelSeat};
use quantick_control_handlers::{TabDirectory, tab_index};
use quantick_drawings::presets::PresetStore;
use quantick_drawings::{DrawingTool, NewDrawing};
use quantick_layers::LayerRegistry;
use quantick_orderflow::ConfigDoor;
use quantick_session::tab::{CanvasCollapseRestore, LegendFold};
use quantick_session::tab_shell::TabShell;
use quantick_stores::config::AppConfig;
use quantick_stores::workspaces::{TabRecipeSync, WorkspaceBook, WorkspaceRecipe};
use quantick_ui_model::error::ModelError;
use quantick_ui_model::pane_menu_apply::PaneMenuWrite;
use quantick_ui_model::tab_record::{self, saved_tab_of, shown_recipe};
use quantick_workspace::book_upkeep::TabRecipeHost;
use quantick_workspace::canvas_layout::{CanvasLayout, lay_recipe_canvas};

use crate::arrangement_adapter::ArrangementChrome;
use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::workspace_runtime::WorkspaceRuntime;

/// The workspace's surface-free owners for one call: the runtime, the
/// config, the preset bank new objects open with, the chart layers this
/// build registers, and the window's chrome.
pub struct WorkspaceOwners<'a, S: TabShell + 'static, C> {
    pub runtime: &'a mut WorkspaceRuntime<S>,
    pub config: &'a AppConfig,
    pub presets: &'a PresetStore,
    pub layers: fn() -> LayerRegistry,
    pub chrome: C,
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> WorkspaceOwners<'_, S, C> {
    /// The layout adapter over the same workspace, lending the chrome.
    pub fn layout(&mut self) -> LayoutAdapter<'_, S, &mut C> {
        let runtime = &mut *self.runtime;
        let (store, book) = runtime.workspace.files.layouts_with_book();
        LayoutAdapter {
            active: runtime.tabs.active_index(),
            tabs: &mut runtime.tabs,
            indicators: &mut runtime.indicators,
            store,
            book,
            chrome: &mut self.chrome,
        }
    }
}

impl<S: TabShell + 'static, C> TabDirectory for WorkspaceOwners<'_, S, C> {
    fn active_tab_index(&self) -> usize {
        self.runtime.tabs.active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.runtime.tabs.position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.runtime.tabs.id_at(index)
    }
}

/// The annotate tier's tabs and panes, and the preset bank new objects open with.
impl<S: TabShell + 'static, C> AnnotateOwner for WorkspaceOwners<'_, S, C>
where
    S::Pane: AnnotatedPane,
{
    fn tab_count(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn drawing_side(&self, index: usize) -> PaneSide {
        annotated_side(self.runtime.tabs[index].drawing_side())
    }
    fn time_pane_count(&self, index: usize) -> usize {
        self.runtime.tabs[index].time_panes.len()
    }
    fn sides(&self, index: usize) -> Vec<PaneSide> {
        let tab = &self.runtime.tabs[index];
        tab.sides().map(annotated_side).collect()
    }
    fn new_drawing(&self, index: usize, side: PaneSide, tool: DrawingTool) -> NewDrawing {
        let pane = &self.runtime.tabs[index].pane(pane_side(side)).drawings;
        pane.preset_context(self.presets).new_drawing(tool)
    }
    fn pane_mut(&mut self, index: usize, side: PaneSide) -> &mut dyn AnnotatedPane {
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.pane_mut(pane_side(side))
    }
}

/// The order-flow panel's calls resolve the tab among the workspace's own,
/// read the lights from its theme and ask the chrome whether the flow pane
/// was on screen.
impl<S: TabShell + 'static, C: ArrangementChrome<S>> OrderflowSettingsOwner
    for WorkspaceOwners<'_, S, C>
{
    fn panel_seat(&mut self, tab: u64) -> Result<PanelSeat<'_>, ControlError> {
        let index = tab_index(&self.runtime.tabs, Some(WireU64::new(tab)))?;
        let lights_offered = self.runtime.theme().has_lit_flow();
        let (tab, folds) = (self.runtime.tabs.with_panel_folds(index))
            .ok_or_else(|| ControlError::invalid_request("the tab closed while the call ran"))?;
        let flow_shown = self.chrome.flow_band_drawn(tab);
        let view = (tab.flow_pane.orderflow.as_mut())
            .ok_or_else(|| ControlError::invalid_request("the flow pane has no tape"))?;
        Ok(PanelSeat {
            panel: &mut view.settings_panel,
            folds,
            asset: &tab.core.symbol,
            flow_shown,
            lights_offered,
        })
    }
}

/// What the tab shows now, as a recipe.
#[must_use]
pub fn live_recipe<S: TabShell + 'static>(
    runtime: &WorkspaceRuntime<S>,
    id: u64,
) -> Option<WorkspaceRecipe>
where
    S::Flow: ConfigDoor,
{
    let tab = runtime.tabs.by_id(id)?;
    let (style, window) = (&runtime.style, &runtime.footprint_config);
    let layouts = runtime.workspace.files.layouts().book();
    let recipe = tab
        .canvas
        .with_canvas(shown_recipe(tab, style, window, layouts));
    Some(recipe.cut_to_canvas(&tab.canvas.state, &tab.canvas.seats))
}

/// Reading a tab into a recipe and putting a recipe on a tab, for the book's
/// upkeep (`quantick_workspace::book_upkeep`).
impl<S: TabShell + 'static, C: LayoutChrome<S>> TabRecipeHost for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn recipe_book(&self) -> (&WorkspaceBook, &TabRecipeSync) {
        self.runtime.workspace.files.book().parts()
    }
    fn recipe_book_mut(&mut self) -> (&mut WorkspaceBook, &mut TabRecipeSync) {
        self.runtime.workspace.files.book_mut().parts_mut()
    }
    fn recipe_tabs(&self) -> Vec<u64> {
        let tabs = self.runtime.tabs.iter_with_ids();
        tabs.map(|(id, _)| id).collect()
    }
    fn active_recipe_tab(&self) -> u64 {
        self.runtime.tabs.active_id()
    }
    fn tab_settled(&self, id: u64) -> bool {
        self.runtime.tabs.by_id(id).is_some_and(|tab| {
            tab.panes().all(|(pane, _)| pane.layout_seeded())
                && tab.time_panes.len() >= tab.canvas.layout.preset().time_panes()
        })
    }
    fn live_recipe(&self, id: u64) -> Option<WorkspaceRecipe> {
        live_recipe(self.runtime, id)
    }
    fn recipe_tab_symbol(&self, id: u64) -> Option<String> {
        let tab = self.runtime.tabs.by_id(id);
        tab.map(|tab| tab.core.symbol.clone())
    }
    fn recipe_tab_layout(&self, id: u64) -> Option<String> {
        let layouts = self.runtime.layout_state();
        let shown = layouts.pane_layout(id, ChartSide::Flow);
        Some(layouts.layouts().get(shown)?.name.clone())
    }
    fn new_tab_recipe(&self, id: u64) -> WorkspaceRecipe {
        let indicators = &self.runtime.layout_state().layouts().active().indicators;
        tab_record::new_tab_recipe(self.runtime.tabs.by_id(id), self.config, indicators)
    }
    fn recipe_signal(&self, id: u64) -> u64 {
        let (runtime, tab) = (&*self.runtime, self.runtime.tabs.by_id(id));
        let revision = runtime.workspace.files.layouts().revision();
        tab_record::recipe_signal(tab, revision, &runtime.style, &runtime.footprint_config)
    }
    fn pin_tab_footprint(&mut self, id: u64) {
        let runtime = &mut *self.runtime;
        let (window, tabs) = (&runtime.footprint_config, &mut runtime.tabs);
        let panes = tabs
            .by_id_mut(id)
            .into_iter()
            .flat_map(|tab| tab.panes_mut());
        for pane in panes {
            pane.presentation.footprint.config.pin_current_style(window);
        }
    }
    fn apply_recipe_canvas(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_canvas(self.runtime, id, recipe);
        self.apply_recipe_switches(id, recipe);
    }
    fn apply_recipe_switches(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_switches(self.runtime, id, recipe, &(self.layers)());
    }
    fn apply_recipe_indicators(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        self.layout().ops().show_recipe(id, recipe);
    }
}

fn apply_recipe_canvas<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    id: u64,
    recipe: &WorkspaceRecipe,
) where
    S::Flow: ConfigDoor,
{
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    // The recipe's bar rules win where it names one; elsewhere a pane keeps its own.
    let saved = saved_tab_of(tab);
    let default = quantick_engine::DEFAULT_TIME_INTERVAL_MS;
    let bars = recipe.context_bars_over(&saved.context_bars);
    let intervals = quantick_stores::ui_state::saved_context_intervals(&bars, None, default);
    let legends = LegendFold {
        flow: tab.flow_pane.legend_collapsed,
        time: tab.time_pane().is_some_and(|pane| pane.legend_collapsed),
    };
    tab.restore_canvas(
        CanvasLayout::of_recipe(recipe),
        recipe.split_fraction,
        CanvasCollapseRestore {
            context: recipe.context_collapsed,
            flow: recipe.flow_collapsed,
            heights: &recipe.context_heights,
            collapsed_slots: &recipe.context_panes_collapsed,
        },
        None,
        &intervals,
        legends,
    );
    let model = &mut tab.canvas.model;
    lay_recipe_canvas(&mut model.state, &mut model.seats, recipe);
    let mut monitors = quantick_platform::monitors();
    monitors.push(quantick_workspace::canvas::PRIMARY_MONITOR.to_owned());
    let area = tab.canvas.area();
    tab.canvas.state.settle_monitors(&monitors, area);
}

fn apply_recipe_switches<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    id: u64,
    recipe: &WorkspaceRecipe,
    registered: &LayerRegistry,
) where
    S::Flow: ConfigDoor,
{
    let window = &runtime.footprint_config;
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    let saved = saved_tab_of(tab);
    if let Some(styles) = &recipe.candle_styles {
        tab.restore_candle_styles(styles);
    }
    tab_record::put_bar_rules(&saved, recipe, |address, spec| {
        let set = tab.set_pane_bar_spec(address, spec);
        set.map(drop)
            .map_err(|error| ModelError::host(error.to_string()))
    });
    for (pane, side) in tab.panes_with_sides_mut() {
        let (pane, index) = (PaneMenuWrite::of(&mut **pane), side.index());
        tab_record::put_pane_recipe(pane, recipe, index, registered.layers(), window);
    }
}
