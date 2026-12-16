//! The window's side of the workspace book: reading a tab into a recipe and
//! putting a recipe on a tab, for [`WorkspaceCalls`]. The upkeep is
//! `quantick_workspace::book_upkeep`'s; what a row does is
//! `quantick_control_handlers::workspace_book`'s.
use quantick_stores::footprint_config::FootprintConfig;
use quantick_stores::workspaces::{TabRecipeSync, WorkspaceBook, WorkspaceRecipe};
use quantick_ui_model::tab_recipe::{
    self, RecipeLanding, apply_recipe_canvas, apply_recipe_switches, tab_settled,
};
use quantick_ui_model::tab_record;
use quantick_workspace::book_upkeep::TabRecipeHost;

use super::workspace_calls::WorkspaceCalls;
use super::workspace_runtime::WorkspaceRuntime as Runtime;
use crate::pane::PaneSide;

impl TabRecipeHost for WorkspaceCalls<'_> {
    fn recipe_book(&self) -> (&WorkspaceBook, &TabRecipeSync) {
        self.runtime.workspace.files.book().parts()
    }
    fn recipe_book_mut(&mut self) -> (&mut WorkspaceBook, &mut TabRecipeSync) {
        self.runtime.workspace.files.book_mut().parts_mut()
    }
    fn recipe_tabs(&self) -> Vec<u64> {
        self.runtime
            .tabs
            .iter_with_ids()
            .map(|(id, _)| id)
            .collect()
    }
    fn active_recipe_tab(&self) -> u64 {
        self.runtime.tabs.active_id()
    }
    fn tab_settled(&self, id: u64) -> bool {
        self.runtime.tabs.by_id(id).is_some_and(tab_settled)
    }
    fn live_recipe(&self, id: u64) -> Option<WorkspaceRecipe> {
        live_recipe(self.runtime, id)
    }
    fn recipe_tab_symbol(&self, id: u64) -> Option<String> {
        self.runtime
            .tabs
            .by_id(id)
            .map(|tab| tab.core.symbol.clone())
    }
    fn recipe_tab_layout(&self, id: u64) -> Option<String> {
        let layouts = self.runtime.layout_state();
        let shown = layouts.pane_layout(id, PaneSide::Flow);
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
        for pane in tabs
            .by_id_mut(id)
            .into_iter()
            .flat_map(|tab| tab.panes_mut())
        {
            pane.presentation.footprint.config.pin_current_style(window);
        }
    }
    fn apply_recipe_canvas(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        let (window, tabs) = (&self.runtime.footprint_config, &mut self.runtime.tabs);
        if let Some(tab) = tabs.by_id_mut(id) {
            apply_recipe_canvas(tab, recipe, &landing(window), quantick_platform::monitors());
        }
    }
    fn apply_recipe_switches(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        let (window, tabs) = (&self.runtime.footprint_config, &mut self.runtime.tabs);
        if let Some(tab) = tabs.by_id_mut(id) {
            apply_recipe_switches(tab, recipe, &landing(window));
        }
    }
    fn apply_recipe_indicators(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        self.layout().ops().show_recipe(id, recipe);
    }
}

/// What the window lends a recipe's landing.
fn landing(window: &FootprintConfig) -> RecipeLanding<'_> {
    RecipeLanding {
        window,
        layers: crate::pane::registered_layers().layers().to_vec(),
        default_interval_ms: crate::time_header::DEFAULT_INTERVAL_MS,
    }
}

/// What the tab shows now, as a recipe, over the window's style, footprint
/// setup and layout book.
pub(super) fn live_recipe(runtime: &Runtime, id: u64) -> Option<WorkspaceRecipe> {
    let tab = runtime.tabs.by_id(id)?;
    let layouts = runtime.workspace.files.layouts().book();
    let window = &runtime.footprint_config;
    Some(tab_recipe::live_recipe(
        tab,
        &runtime.style,
        window,
        layouts,
    ))
}
