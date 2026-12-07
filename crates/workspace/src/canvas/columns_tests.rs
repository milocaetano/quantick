//! The column painter's folds, the pane a layout switch reveals and when the
//! column painter draws.

use super::*;

const AREA: CanvasRect = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);

fn layout(id: &str) -> &'static LayoutPreset {
    preset(id).unwrap()
}

#[test]
fn a_switch_reveals_the_pane_that_appeared() {
    let (flow, time, split) = (layout("flow"), layout("time"), layout("time+flow"));
    assert_eq!(revealed(time, flow), Some(PaneKind::Flow));
    assert_eq!(revealed(flow, time), Some(PaneKind::Time));
    assert_eq!(revealed(flow, split), Some(PaneKind::Time));
    assert_eq!(revealed(time, split), Some(PaneKind::Flow));
    assert_eq!(revealed(split, layout("stack2+flow")), None);
}

#[test]
fn a_preset_counts_its_panes_by_kind() {
    let stacked = layout("stack2+flow");
    assert_eq!(stacked.count(PaneKind::Time), 2);
    assert_eq!(stacked.count(PaneKind::Flow), 1);
    assert_eq!(layout("flow").count(PaneKind::Time), 0);
}

#[test]
fn the_column_painter_draws_only_its_own_preset_untouched() {
    let split = layout("time+flow");
    let mut state = CanvasState::from_preset(split);
    assert!(state.column_painted(split, true));
    assert!(!state.column_painted(split, false));
    assert!(!state.column_painted(layout("time"), true));
    let slot = state.panes()[0].0;
    state.minimize(slot).unwrap();
    assert!(!state.column_painted(split, true));
    let mut floated = CanvasState::from_preset(split);
    floated.float(slot, AREA).unwrap();
    assert!(!floated.column_painted(split, true));
}

/// A fold is one rail in the canvas model whichever painter draws it: folded
/// on a column layout, it stays the same rail when a floating chart drops
/// the tab onto the tree and when the chart leaves again, reads back the
/// same both ways, and a drag from it reopens it.
#[test]
fn a_column_fold_stays_one_rail_across_the_painter_switch() {
    for (id, flow) in [("time+flow", true), ("stack2+flow", false)] {
        let preset = layout(id);
        let mut state = CanvasState::from_preset(preset);
        assert!(state.fold_flow_side(flow, true), "{id}");
        let folds = state.flow_side_folds();
        assert!(
            state.column_painted(preset, true),
            "{id}: the column painter draws its fold"
        );
        let one_rail = |state: &CanvasState| {
            let rails = tree_rails(state, AREA, CANVAS_DIVIDER_PX);
            rails.len() == 1 && (rails[0].rect.w - COLLAPSED_PANE_WIDTH_PX).abs() < 1e-3
        };
        assert!(one_rail(&state), "{id}");
        let float = state.add(PaneKind::Time, AREA).unwrap();
        assert!(
            !state.column_painted(preset, true),
            "{id}: the tree paints now"
        );
        assert!(one_rail(&state), "{id}: still one rail on the tree");
        assert_eq!(state.flow_side_folds(), folds, "{id}: the same readback");
        state.remove(float).unwrap();
        assert!(
            state.column_painted(preset, true),
            "{id}: back on the columns"
        );
        assert!(one_rail(&state), "{id}: still one rail");
        assert_eq!(state.flow_side_folds(), folds, "{id}");
        let seam = SeamAddress {
            path: Vec::new(),
            index: 0,
        };
        let mut held = None;
        let by = if flow { -800.0 } else { 800.0 };
        state
            .step_seam_drag(&mut held, (&seam, by, true), AREA)
            .unwrap();
        assert_eq!(
            state.flow_side_folds(),
            (false, false),
            "{id}: a drag reopens it"
        );
        assert!(state.column_painted(preset, true), "{id}");
    }
}

/// A strip from the pane menu is no column fold: the tree paints it.
#[test]
fn a_menu_strip_keeps_the_tree_painting() {
    let preset = layout("time+flow");
    let mut state = CanvasState::from_preset(preset);
    state.minimize(0).unwrap();
    assert!(!state.column_painted(preset, true));
}

/// A chart docked beside the flow pane while the charts there are folded:
/// the readback still says the context is folded while any rail stands.
#[test]
fn the_context_readback_agrees_with_a_rail_after_a_dock() {
    let mut state = CanvasState::from_preset(layout("time+flow"));
    assert!(state.fold_flow_side(false, true));
    let float = state.add(PaneKind::Time, AREA).unwrap();
    state.dock(float, DockTarget::Canvas(Edge::Right)).unwrap();
    assert_eq!(tree_rails(&state, AREA, CANVAS_DIVIDER_PX).len(), 1);
    assert_eq!(state.flow_side_folds(), (true, false));
}

/// The stack's charts, top to bottom, of a canvas laid out as `id`.
fn stacked(id: &str) -> (CanvasState, Vec<PaneSlot>) {
    let state = CanvasState::from_preset(layout(id));
    let panes = state.tree().panes().into_iter();
    let slots = panes.filter(|(_, kind)| *kind == PaneKind::Time);
    let slots = slots.map(|(slot, _)| slot).collect();
    (state, slots)
}

/// A chart folded inside the stack is one rail of the canvas model, and the
/// column painter still draws the canvas: its fold is no column fold, the
/// stack folded whole is the column's own and stays so, and a save that
/// keeps only the preset, the split and the stack's flags rebuilds it.
#[test]
fn a_stacked_chart_folds_in_the_model_and_the_columns_still_draw() {
    let preset = layout("stack2+flow");
    let (mut state, slots) = stacked("stack2+flow");
    assert!(state.rail_stack(&slots, &[true, false]));
    assert_eq!(
        state.railed().iter().copied().collect::<Vec<_>>(),
        [slots[0]]
    );
    assert!(state.column_painted(preset, true), "the columns draw it");
    assert_eq!(state.flow_side_folds(), (false, false), "no column fold");
    assert_eq!(
        state.saved_form(preset, 0.4, true),
        None,
        "rebuilt from flags"
    );
    assert!(!state.rail_stack(&slots, &[true, false]), "again: nothing");
    assert!(
        !state.rail_stack(&slots, &[true, true]),
        "never the stack whole"
    );
    assert!(state.rail_stack(&slots, &[false, true]));
    assert_eq!(
        state.railed().iter().copied().collect::<Vec<_>>(),
        [slots[1]]
    );

    // The column folded whole stays the column's fold; the stack's folds
    // inside it are what its reopening keeps.
    assert!(state.fold_flow_side(false, true));
    assert_eq!(state.stack_folds(), [false, true]);
    assert!(
        state.rail_stack(&slots, &[false, false]),
        "kept, not railed"
    );
    assert_eq!(state.flow_side_folds(), (true, false), "the column's own");
    assert_eq!(state.stack_folds(), [false, false]);
}

/// The flow pane folds and opens beside a folded stacked chart without
/// opening it, by the call and by the column painter's divider; restoring
/// the chart by name and the context's expand open it.
#[test]
fn a_stacked_fold_outlives_the_flow_fold_and_opens_by_name() {
    let preset = layout("stack2+flow");
    let (mut state, slots) = stacked("stack2+flow");
    state.rail_stack(&slots, &[false, true]);
    assert!(state.fold_flow_side(true, true));
    assert!(state.railed().contains(&slots[1]), "the flow fold keeps it");
    assert!(state.column_painted(preset, true));
    let (mut hold, mut split) = (None, 0.4);
    let press = Hand::of([true, true, false], 0.0);
    state.column_hand((&mut hold, &mut split), press, (1592.0, 1600.0));
    let drag = Hand::of([false, true, true], -900.0);
    assert!(state.column_hand((&mut hold, &mut split), drag, (1592.0, 1600.0)));
    assert_eq!(state.flow_side_folds(), (false, false), "the flow opened");
    assert!(
        state.railed().contains(&slots[1]),
        "the stacked chart did not"
    );
    assert!(state.restore(slots[1]).unwrap());
    assert!(state.railed().is_empty());
    state.rail_stack(&slots, &[true, false]);
    assert!(state.fold_context(false), "the context's expand opens it");
    assert!(state.railed().is_empty());
}

/// "3 stacked + Flow" is drawn from the tree: a stacked chart folds there
/// by its seam, and is no column fold either.
#[test]
fn a_chart_of_three_stacked_folds_on_the_tree() {
    let (mut state, slots) = stacked("stack3+flow");
    let seam = SeamAddress {
        path: vec![0],
        index: 0,
    };
    let mut held = None;
    state
        .step_seam_drag(&mut held, (&seam, -900.0, true), AREA)
        .unwrap();
    assert_eq!(
        state.railed().iter().copied().collect::<Vec<_>>(),
        [slots[0]]
    );
    assert_eq!(state.flow_side_folds(), (false, false));
}

/// A chart folded inside the grid beside the flow pane stays folded while
/// the flow pane folds and reopens, and while the grid folds whole and
/// reopens: the tree's layouts keep inner folds as the stack does.
#[test]
fn an_inner_fold_of_the_grid_outlives_the_side_folds() {
    let (mut state, slots) = stacked("grid4+flow");
    let seam = SeamAddress {
        path: vec![0, 0],
        index: 0,
    };
    let mut held = None;
    state
        .step_seam_drag(&mut held, (&seam, -900.0, true), AREA)
        .unwrap();
    let inner = || vec![slots[0]];
    let railed = |state: &CanvasState| state.railed().iter().copied().collect::<Vec<_>>();
    assert_eq!(railed(&state), inner());
    for side in [true, false] {
        assert!(state.fold_flow_side(side, true), "fold {side}");
        assert!(state.fold_flow_side(side, false), "open {side}");
        assert_eq!(railed(&state), inner(), "after {side}");
    }
}

/// A save of a stacked layout keeps the stack's folds as its flags, folded
/// inside a column folded whole too, and the recipe's canvas rebuilds them.
#[test]
fn the_stack_folds_round_trip_through_the_flags() {
    let preset = layout("stack2+flow");
    let (mut state, slots) = stacked("stack2+flow");
    assert!(state.rail_stack(&slots, &[false, true]));
    for whole in [false, true] {
        if whole {
            assert!(state.fold_flow_side(false, true));
        }
        assert_eq!(state.stack_folds(), [false, true], "whole {whole}");
        assert_eq!(state.saved_form(preset, 0.4, true), None, "whole {whole}");
        let rebuilt = CanvasState::from_preset_split(preset, Some(0.4))
            .with_folds(whole, false)
            .with_stack_folds(&[false, true]);
        assert_eq!(rebuilt.railed(), state.railed(), "whole {whole}");
        assert_eq!(rebuilt.stack_folds(), [false, true], "whole {whole}");
    }
}

/// A chart folded inside the context column folded whole stays folded when
/// the flow pane folds, which opens the column, and when the flow pane is
/// asked open while the column stays folded.
#[test]
fn a_kept_fold_outlives_the_flow_pane_either_way() {
    let preset = layout("stack2+flow");
    let (mut state, slots) = stacked("stack2+flow");
    state.rail_stack(&slots, &[false, true]);
    assert!(state.fold_flow_side(false, true), "the column folds whole");
    assert!(!state.fold_flow_side(true, false), "the flow pane is open");
    assert_eq!(state.stack_folds(), [false, true], "asked open, still kept");
    assert!(state.fold_flow_side(true, true), "the flow pane folds");
    assert_eq!(state.flow_side_folds(), (false, true));
    assert_eq!(state.stack_folds(), [false, true], "the column opened");
    assert!(state.railed().contains(&slots[1]));
    assert!(state.column_painted(preset, true));
}

/// The divider rule, one row per case: the pointer `wanted` points into a
/// canvas `width` wide, the drag having started with the context or the flow
/// column folded (`from`).
#[test]
fn a_divider_drag_holds_folds_or_opens_by_where_the_pointer_is() {
    use ColumnDrag::{FoldContext, FoldFlow, Hold, Open};
    const W: f32 = AREA.w;
    let (open, context, flow) = ((false, false), (true, false), (false, true));
    let (low, high) = (MIN_PANE_WIDTH_PX / W, (W - MIN_PANE_WIDTH_PX) / W);
    for (row, wanted, width, from, asked) in [
        ("context rail at its edge", 3.0, W, context, Hold),
        ("flow rail at its edge", W - 3.0, W, flow, Hold),
        ("at the left edge", 0.0, W, open, FoldContext),
        ("left threshold", 100.0, W, open, FoldContext),
        ("right threshold", W - 100.0, W, open, FoldFlow),
        ("under the left floor", 150.0, W, open, Open(low)),
        ("under the right floor", W - 150.0, W, open, Open(high)),
        ("mid canvas", 800.0, W, open, Open(0.5)),
        ("off the context rail", 400.0, W, context, Open(0.25)),
        ("off the flow rail", 1200.0, W, flow, Open(0.75)),
        ("too narrow for floors", 130.0, 400.0, open, Open(0.325)),
    ] {
        assert_eq!(column_drag(wanted, width, from), asked, "{row}");
    }
}
