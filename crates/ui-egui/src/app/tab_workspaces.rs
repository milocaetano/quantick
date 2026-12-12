//! The window's side of the workspace book: reading a tab into a recipe and
//! putting a recipe on a tab, for [`WorkspaceCalls`]. The upkeep is
//! `quantick_workspace::book_upkeep`'s; what a row does is
//! `quantick_control_handlers::workspace_book`'s.
use quantick_layers::{apply_states, recipe_states};
use quantick_stores::workspaces::{TabRecipeSync, WorkspaceBook, WorkspaceRecipe};
use quantick_ui_model::tab_record::{self, saved_tab_of, shown_recipe};
use quantick_workspace::book_upkeep::TabRecipeHost;
use quantick_workspace::canvas_layout::lay_recipe_canvas;

use super::layout_wiring::LayoutAdapter;
use super::workspace_calls::WorkspaceCalls;
use super::workspace_runtime::WorkspaceRuntime as Runtime;
use crate::pane::PaneSide;
use crate::tab::{CanvasCollapseRestore, LegendFold};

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
        self.runtime.tabs.by_id(id).is_some_and(|tab| {
            tab.panes().all(|(pane, _)| pane.layout_seeded())
                && tab.time_panes.len() >= tab.canvas.layout.preset().time_panes()
        })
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
        apply_recipe_canvas(self.runtime, id, recipe);
    }
    fn apply_recipe_switches(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_switches(self.runtime, id, recipe);
    }
    fn apply_recipe_indicators(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_indicators(self.layout(), id, recipe);
    }
}

/// What the tab shows now, as a recipe.
pub(super) fn live_recipe(runtime: &Runtime, id: u64) -> Option<WorkspaceRecipe> {
    let tab = runtime.tabs.by_id(id)?;
    let (style, window) = (&runtime.style, &runtime.footprint_config);
    let layouts = runtime.workspace.files.layouts().book();
    let recipe = tab
        .canvas
        .with_canvas(shown_recipe(tab, style, window, layouts));
    Some(recipe.cut_to_canvas(&tab.canvas.state, &tab.canvas.seats))
}

fn apply_recipe_canvas(runtime: &mut Runtime, id: u64, recipe: &WorkspaceRecipe) {
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    // The recipe's bar rules win where it names one; elsewhere a pane keeps its own.
    let saved = saved_tab_of(tab);
    let intervals =
        super::saved_context_intervals(&recipe.context_bars_over(&saved.context_bars), None);
    let legends = LegendFold {
        flow: tab.flow_pane.legend_collapsed,
        time: tab.time_pane().is_some_and(|pane| pane.legend_collapsed),
    };
    tab.restore_canvas(
        crate::tab::CanvasLayout::of_recipe(recipe),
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
    lay_recipe_canvas(
        &mut tab.canvas.model.state,
        &mut tab.canvas.model.seats,
        recipe,
    );
    let mut monitors = quantick_platform::monitors();
    monitors.push(quantick_control_handlers::canvas::PRIMARY_MONITOR.to_owned());
    let area = tab.canvas.area();
    tab.canvas.state.settle_monitors(&monitors, area);
    apply_recipe_switches(runtime, id, recipe);
}

fn apply_recipe_switches(runtime: &mut Runtime, id: u64, recipe: &WorkspaceRecipe) {
    let window = &runtime.footprint_config;
    let named = recipe.footprint_style.as_deref();
    let style = named.and_then(crate::footprint_config::FootprintStyle::from_id);
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    let saved = saved_tab_of(tab);
    if let Some(styles) = &recipe.candle_styles {
        tab.restore_candle_styles(styles);
    }
    tab_record::put_bar_rules(&saved, recipe, |address, spec| {
        let set = tab.set_pane_bar_spec(address, spec);
        set.map(drop).map_err(|error| error.to_string())
    });
    for (pane, side) in tab.panes_with_sides_mut() {
        if recipe.reset_presentation {
            pane.presentation.footprint.config.set_own(None);
        }
        apply_states(
            &mut pane.layer_write(),
            &recipe_states(
                crate::pane::registered_layers().layers(),
                recipe.for_pane(side.index()).1,
                recipe.reset_presentation,
            ),
        );
        if let Some(style) = style {
            pane.presentation.footprint.config.pin_style(style, window);
        }
        (pane.price_view).set_flip_on_drag(recipe.flip_on_drag(side.index()));
    }
}

fn apply_recipe_indicators(mut layouts: LayoutAdapter<'_>, id: u64, recipe: &WorkspaceRecipe) {
    layouts.ops().own_copies();
    let panes = layouts.tabs.by_id(id).map(|tab| tab.panes());
    let sets = panes.into_iter().flatten();
    let sets = sets.map(|(pane, side)| (pane.id, recipe.for_pane(side.index()).0));
    let shown = layouts.store.session_mut().landing_sets(sets);
    layouts.ops().show_sets(shown);
}
