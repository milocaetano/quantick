use super::*;
use crate::workspace_recipe::{DeclaredLayout, WorkspaceRecipe};

/// A stacked layout's recipe rebuilds the chart it saved folded: what a
/// workspace switch puts on the tab is what a restore does.
#[test]
fn a_recipe_rebuilds_its_folded_stacked_chart() {
    let recipe = WorkspaceRecipe {
        layout: DeclaredLayout::TimeTimeAndFlow,
        context_panes_collapsed: vec![false, true],
        ..WorkspaceRecipe::default()
    };
    let state = recipe_canvas(&recipe);
    assert_eq!(state.stack_folds(), [false, true]);
    assert_eq!(state.railed().len(), 1);
    let flat = WorkspaceRecipe {
        canvas: Some(crate::canvas::CanvasState::from_preset(
            crate::canvas::preset("stack3+flow").unwrap(),
        )),
        context_panes_collapsed: vec![false, true, false],
        ..recipe
    };
    assert!(recipe_canvas(&flat).railed().is_empty(), "the tree's own");
}

/// A recipe from before the canvas model opens on its declared layout;
/// one with a saved canvas on that canvas's preset. The canvas it
/// restores holds the layout's panes, folds as saved.
#[test]
fn a_recipe_opens_on_its_saved_canvas_else_its_declared_layout() {
    let old = WorkspaceRecipe {
        layout: DeclaredLayout::TimeAndFlow,
        flow_collapsed: true,
        ..WorkspaceRecipe::default()
    };
    assert_eq!(CanvasLayout::of_recipe(&old), CanvasLayout::TimeAndFlow);
    let state = recipe_canvas(&old);
    let kinds: Vec<PaneKind> = state.tree().panes().into_iter().map(|(_, k)| k).collect();
    assert_eq!(kinds, [PaneKind::Time, PaneKind::Flow]);
    let preset = crate::canvas::preset("time").expect("a preset");
    let saved = WorkspaceRecipe {
        canvas: Some(crate::canvas::CanvasState::from_preset(preset)),
        ..old
    };
    assert_eq!(CanvasLayout::of_recipe(&saved), CanvasLayout::Time);
    assert_eq!(recipe_canvas(&saved).tree(), preset.tree);
}
