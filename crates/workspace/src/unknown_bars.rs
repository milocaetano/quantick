//! Saved bar specs naming a kind this build does not have.
//!
//! Such a pane opens on the default tick bar: its indicators and the rest of
//! the file stay as they were, and no old number is carried over. Run on every
//! workspace as it is read, before anything parses a pane's rule.

use quantick_engine::bar_registry::BUILTIN_BARS;

use crate::arrangement_document::SavedTab;
use crate::workspace_document::Workspace;
use crate::workspace_recipe::WorkspaceRecipe;

fn rules<'a>(rules: impl IntoIterator<Item = &'a mut String>) -> bool {
    // Counted, not `any`, which would stop at the first one.
    let replaced = rules
        .into_iter()
        .filter_map(|rule| BUILTIN_BARS.replace_unknown(rule).then_some(()));
    replaced.count() > 0
}

pub(crate) fn recipe(recipe: &mut WorkspaceRecipe) -> bool {
    let panes = recipe
        .panes
        .iter_mut()
        .filter_map(|pane| pane.bars.as_mut());
    rules(panes.chain(recipe.legacy_context_bars.iter_mut()))
}

fn tab(saved: &mut SavedTab) -> bool {
    let own = std::iter::once(&mut saved.flow_bars)
        .chain(saved.time_bars.as_mut())
        .chain(saved.context_bars.iter_mut());
    let mut replaced = rules(own);
    let held = [&mut saved.workspace_copy, &mut saved.workspace_settled];
    for held in (held.into_iter().flatten()).chain(saved.workspace_parked.values_mut()) {
        replaced |= recipe(held);
    }
    replaced
}

impl Workspace {
    /// Put every unknown bar rule on the default tick bar, and say in
    /// [`Self::replaced_bars`] whether there was one.
    pub fn replace_unknown_bars(&mut self) {
        let bookmarked = self
            .saved
            .iter_mut()
            .flat_map(|one| one.tabs.iter_mut().chain(one.parked.iter_mut()));
        for saved in self
            .tabs
            .iter_mut()
            .chain(self.parked.iter_mut())
            .chain(bookmarked)
        {
            self.replaced_bars |= tab(saved);
        }
    }
}
