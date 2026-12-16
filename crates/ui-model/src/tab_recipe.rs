//! A workspace recipe on a session tab: reading what the tab shows as a recipe
//! and landing a recipe on it, decided where the tab's canvas, bar rules and
//! pane switches can all be reached without a window.
//!
//! Contract: the window lends the inputs only it owns (the registered layers,
//! the platform's monitors, the opening interval) as [`RecipeLanding`], and the
//! pane lends its write door as [`PaneRecordWrite`]. The book's upkeep decides
//! when a recipe lands (`quantick_workspace::book_upkeep`); this module decides
//! how, so the same landing is read by the chart, the control plane and the
//! tests.

use quantick_layers::ChartLayer;
use quantick_session::tab::{CanvasCollapseRestore, LegendFold, Tab};
use quantick_session::tab_shell::TabShell;
use quantick_stores::footprint_config::FootprintConfig;
use quantick_workspace::canvas::PRIMARY_MONITOR;
use quantick_workspace::canvas_layout::{CanvasLayout, lay_recipe_canvas};
use quantick_workspace::layout_document::LayoutBook;
use quantick_workspace::workspace_recipe::WorkspaceRecipe;

use crate::error::ModelError;
use crate::pane_menu_apply::PaneMenuWrite;
use crate::tab_record::{
    PaneRecordRead, put_bar_rules, put_pane_recipe, saved_tab_of, shown_recipe,
};
use quantick_chart::style::ChartStyle;
use quantick_session::pane_stack::StackPane as _;

/// A chart pane's write door, as a recipe's landing reaches it.
pub trait PaneRecordWrite: PaneRecordRead {
    /// The pane's writable fields, borrowed one by one.
    fn menu_write(&mut self) -> PaneMenuWrite<'_, Self::Flow>;
}

/// What only the window knows when a recipe lands.
pub struct RecipeLanding<'a> {
    /// The window's footprint setup, which a recipe's style is pinned over.
    pub window: &'a FootprintConfig,
    /// The layers the window registers.
    pub layers: Vec<ChartLayer>,
    /// The interval a context chart opens on when a recipe names none.
    pub default_interval_ms: i64,
}

/// Whether every pane of `tab` stands: each has seeded its layout and the
/// canvas has built all the context panes its preset names.
#[must_use]
pub fn tab_settled<S: TabShell>(tab: &Tab<S>) -> bool {
    tab.panes().all(|(pane, _)| pane.core().layout_seeded())
        && tab.time_panes.len() >= tab.canvas.layout.preset().time_panes()
}

/// What `tab` shows now, as a recipe.
#[must_use]
pub fn live_recipe<S: TabShell>(
    tab: &Tab<S>,
    style: &ChartStyle,
    window: &FootprintConfig,
    layouts: &LayoutBook,
) -> WorkspaceRecipe
where
    S::Pane: PaneRecordRead,
{
    let recipe = tab
        .canvas
        .with_canvas(shown_recipe(tab, style, window, layouts));
    recipe.cut_to_canvas(&tab.canvas.state, &tab.canvas.seats)
}

/// Lay `recipe`'s canvas on `tab`, settle its floated windows over
/// `platform_monitors` and the primary one, then land its switches.
pub fn apply_recipe_canvas<S: TabShell>(
    tab: &mut Tab<S>,
    recipe: &WorkspaceRecipe,
    landing: &RecipeLanding<'_>,
    platform_monitors: Vec<String>,
) where
    S::Pane: PaneRecordWrite,
{
    // The recipe's bar rules win where it names one; elsewhere a pane keeps its own.
    let saved = saved_tab_of(tab);
    let intervals = quantick_stores::ui_state::saved_context_intervals(
        &recipe.context_bars_over(&saved.context_bars),
        None,
        landing.default_interval_ms,
    );
    let legends = LegendFold {
        flow: tab.flow_pane.legend_collapsed(),
        time: tab.time_pane().is_some_and(|pane| pane.legend_collapsed()),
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
    lay_recipe_canvas(
        &mut tab.canvas.model.state,
        &mut tab.canvas.model.seats,
        recipe,
    );
    let mut monitors = platform_monitors;
    monitors.push(PRIMARY_MONITOR.to_owned());
    let area = tab.canvas.area();
    tab.canvas.state.settle_monitors(&monitors, area);
    apply_recipe_switches(tab, recipe, landing);
}

/// Put `recipe`'s candle styles, bar rules and per-pane switches on `tab`.
pub fn apply_recipe_switches<S: TabShell>(
    tab: &mut Tab<S>,
    recipe: &WorkspaceRecipe,
    landing: &RecipeLanding<'_>,
) where
    S::Pane: PaneRecordWrite,
{
    let saved = saved_tab_of(tab);
    if let Some(styles) = &recipe.candle_styles {
        tab.restore_candle_styles(styles);
    }
    put_bar_rules(&saved, recipe, |address, spec| {
        let set = tab.set_pane_bar_spec(address, spec);
        set.map(drop)
            .map_err(|error| ModelError::host(error.to_string()))
    });
    for (pane, side) in tab.panes_with_sides_mut() {
        let (pane, index) = (pane.menu_write(), side.index());
        put_pane_recipe(pane, recipe, index, &landing.layers, landing.window);
    }
}

#[cfg(test)]
#[path = "tab_recipe_tests.rs"]
mod tests;
