//! A recipe saved before rails, read back: its column fold flag lands on
//! the canvas as a rail where one can stand, and the flags then say what
//! the canvas folds.

use super::*;
use crate::canvas::{CanvasRect, CanvasState, PaneSlot};
use crate::canvas_layout::recipe_canvas;

/// The flow pane's slot in the time+flow preset.
const FLOW: PaneSlot = 1;

/// A time+flow recipe as a base before rails saved it: `canvas` beside the
/// column fold flag, then written and read back.
fn old_save(canvas: CanvasState) -> WorkspaceRecipe {
    let old = WorkspaceRecipe {
        layout: DeclaredLayout::TimeAndFlow,
        context_collapsed: true,
        canvas: Some(canvas),
        ..WorkspaceRecipe::default()
    };
    read(&old)
}

fn read(recipe: &WorkspaceRecipe) -> WorkspaceRecipe {
    toml::from_str(&toml::to_string(recipe).expect("a recipe writes")).expect("and reads")
}

fn time_and_flow() -> CanvasState {
    CanvasState::from_preset(preset("time+flow").expect("registered"))
}

/// The fold flags were cleared only by a layout pick or a divider drag, so
/// a maximized chart kept a canvas with no rail beside `context_collapsed`:
/// read, the fold is one rail under the maximized flow.
#[test]
fn an_old_fold_flag_beside_a_maximized_canvas_reads_as_one_rail() {
    let mut canvas = time_and_flow();
    assert_eq!(canvas.maximize(FLOW), Ok(true), "the flow chart maximized");
    let old = old_save(canvas);
    let canvas = old.canvas.as_ref().expect("the canvas is kept");
    assert_eq!(canvas.railed().len(), 1, "on one rail");
    assert_eq!(canvas.maximized(), Some(FLOW), "under the maximized flow");
    assert_eq!(
        (old.context_collapsed, old.flow_collapsed),
        (true, false),
        "the flags say the column is folded"
    );
    assert_eq!(read(&old), old, "a second read is the first");
    assert_eq!(
        recipe_canvas(&old).flow_side_folds(),
        (true, false),
        "the canvas a tab lands on folds as the flags say"
    );
}

/// With the flow chart floated or minimized no rail can stand beside it,
/// so the fold flag reads as no fold, and the save reads back as itself.
#[test]
fn an_old_fold_flag_with_nowhere_to_rail_reads_as_no_fold() {
    for (case, float) in [("floated", true), ("minimized", false)] {
        let mut canvas = time_and_flow();
        let moved = if float {
            canvas.float(FLOW, CanvasRect::new(100.0, 100.0, 400.0, 300.0))
        } else {
            canvas.minimize(FLOW)
        };
        assert_eq!(moved, Ok(true), "{case}");
        let old = old_save(canvas);
        assert!(!old.context_collapsed, "{case}: no rail, no fold");
        assert_eq!(read(&old), old, "{case}: a second read is the first");
        assert_eq!(
            recipe_canvas(&old).flow_side_folds(),
            (false, false),
            "{case}: the canvas a tab lands on folds nothing"
        );
    }
}
