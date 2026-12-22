//! The context stack's boundary: floors, folds and reopening.

use super::*;
use crate::canvas::CanvasRect;

/// The footer a context chart carries under its plot.
const FOOTER_PX: f32 = 28.0;

fn stack(count: usize) -> ContextStack {
    let mut stack = ContextStack::default();
    stack.heights = vec![PaneWidth::Auto; count];
    stack
}

fn carve(column: CanvasRect, heights: &[PaneWidth]) -> Split {
    split(column.y, column.h, heights)
}

fn length((from, to): split::Span) -> f32 {
    to - from
}

#[test]
fn resizing_one_pair_keeps_its_neighbor_and_short_columns_stay_put() {
    for height in [1500.0, 150.0] {
        let column = CanvasRect::new(10.0, 80.0, 600.0, height);
        let mut stack = stack(3);
        let before = carve(column, &stack.heights);
        let bottom = column.bottom();
        let result = stack.resize(0, bottom, column, before.dividers(), FOOTER_PX);
        let result = result.unwrap();
        let after = carve(column, &stack.heights);
        let (was, now) = (before.dividers[1], after.dividers[1]);
        assert!((split::centre(was) - split::centre(now)).abs() < 0.001);
        if height < 300.0 {
            assert!(!result.changed);
            assert_eq!(before.dividers(), after.dividers());
        } else {
            assert!(result.changed);
            assert!(stack.heights[1].is_collapsed());
            assert_eq!(length(after.panes[1]), 0.0);
        }
    }
}

/// A drag that stays clear of both folds trades height between the pair in
/// the direction it moves: up shrinks the upper chart and grows the lower,
/// down gives it back.
#[test]
fn a_boundary_drag_trades_height_in_the_direction_it_moves() {
    let column = CanvasRect::new(0.0, 40.0, 600.0, 900.0);
    let mut stack = stack(2);
    let lengths = |stack: &ContextStack| {
        let split = carve(column, &stack.heights);
        [length(split.panes[0]), length(split.panes[1])]
    };
    let equal = lengths(&stack);
    for (step, upward) in [(-60.0, true), (120.0, false)] {
        let before = lengths(&stack);
        let dividers = carve(column, &stack.heights).dividers().to_vec();
        let wanted = split::centre(dividers[0]) + step;
        let moved = stack.resize(0, wanted, column, &dividers, FOOTER_PX);
        assert!(moved.unwrap().changed);
        let after = lengths(&stack);
        assert_eq!(
            (after[0] < before[0], after[1] > before[1]),
            (upward, upward),
            "{step} px: {before:?} -> {after:?}"
        );
    }
    assert!(lengths(&stack)[0] > equal[0], "the net drag was downward");
}

/// Fold either chart against its edge and reopen it, over and over; a short
/// column reopens to past the fold threshold, a tall one to the full floor.
#[test]
fn either_context_pane_can_collapse_and_reopen_repeatedly() {
    for (height, reopened) in [(900.0, MIN_PANE_WIDTH_PX), (440.0, COLLAPSE_AT_PX)] {
        let column = CanvasRect::new(0.0, 40.0, 600.0, height);
        let mut stack = stack(2);
        for slot in [0, 1, 1, 0] {
            let before = carve(column, &stack.heights);
            let edge = if slot == 0 { column.y } else { column.bottom() };
            let folded = stack.resize(0, edge, column, before.dividers(), FOOTER_PX);
            assert!(folded.unwrap().changed);
            assert!(stack.heights[slot].is_collapsed());
            let folded = carve(column, &stack.heights);
            assert_eq!(length(folded.panes[slot]), 0.0);
            let middle = column.y + column.h / 2.0;
            let opened = stack.resize(0, middle, column, folded.dividers(), FOOTER_PX);
            assert!(opened.unwrap().changed);
            assert!(stack.heights.iter().all(|height| !height.is_collapsed()));
            let opened = carve(column, &stack.heights);
            assert!(
                opened
                    .panes()
                    .iter()
                    .all(|pane| length(*pane) >= reopened - 0.001)
            );
        }
    }
}

#[test]
fn shares_folds_and_the_named_pair_round_trip() {
    let mut stack = stack(0);
    stack.restore(&[0.4, 0.6], &[true, false]);
    assert_eq!(stack.height_shares(), vec![0.4, 0.6]);
    assert_eq!(stack.collapsed_slots(), vec![true, false]);
    stack.expand();
    assert_eq!(stack.collapsed_slots(), vec![false, false]);
    stack.restore(&[0.3, f32::NAN], &[true, true]);
    assert_eq!(
        stack.heights,
        vec![PaneWidth::Collapsed { restore: 0.3 }, PaneWidth::Auto]
    );
    stack.fold_one(false);
    assert_eq!(stack.collapsed_slots(), vec![false, true]);
    assert_eq!(stack.height_shares(), vec![0.3, 0.5]);
    let pair = ResizeContextPair {
        upper_pane_id: 7,
        lower_pane_id: 9,
        wanted_y: 0.0,
    };
    assert_eq!(stack.pair_index(&pair), Err(ContextResizeError::NotDrawn));
    let column = CanvasRect::new(0.0, 0.0, 10.0, 10.0);
    stack.frame = Some(StackFrame {
        column,
        pane_ids: vec![5, 7, 9],
    });
    assert_eq!(stack.pair_index(&pair), Ok(1));
    let reversed = ResizeContextPair {
        upper_pane_id: 9,
        lower_pane_id: 7,
        wanted_y: 0.0,
    };
    assert_eq!(
        stack.pair_index(&reversed),
        Err(ContextResizeError::NotAdjacent)
    );
}

/// The hand on a divider counts from the press: grabbed off its centre, the
/// first move asks for the divider's place plus that move, never the
/// pointer's own place; let go back where it was pressed, the heights are
/// as they were, automatic ones too.
#[test]
fn a_divider_hand_counts_from_the_press_and_a_return_leaves_the_heights() {
    use crate::canvas::Hand;
    let mut stack = stack(2);
    let frame = |pressed, held, released, delta| Hand::of([pressed, held, released], delta);
    assert_eq!(
        stack.hand(0, frame(true, true, false, 0.0), 400.0),
        None,
        "a press asks nothing"
    );
    assert_eq!(
        stack.hand(0, frame(false, true, false, 10.0), 400.0),
        Some((0, 410.0))
    );
    assert_eq!(
        stack.hand(1, frame(false, false, false, 0.0), 700.0),
        None,
        "another divider idles"
    );
    stack.heights[0] = PaneWidth::Manual(0.6);
    assert_eq!(
        stack.hand(0, frame(false, true, false, -10.0), 410.0),
        Some((0, 400.0))
    );
    assert_eq!(stack.hand(0, frame(false, false, true, 0.0), 400.0), None);
    assert_eq!(
        stack.heights,
        vec![PaneWidth::Auto; 2],
        "back where it started"
    );
    stack.hand(0, frame(true, true, false, 0.0), 400.0);
    stack.hand(0, frame(false, true, false, 30.0), 400.0);
    stack.heights[0] = PaneWidth::Manual(0.6);
    stack.hand(0, frame(false, false, true, 0.0), 430.0);
    assert_eq!(
        stack.heights[0],
        PaneWidth::Manual(0.6),
        "a drag that ends elsewhere keeps its heights"
    );
}

/// Where the boundary below chart `index` of `heights` stands in `column`.
fn boundary(column: CanvasRect, heights: &[PaneWidth], index: usize) -> f32 {
    split::centre(carve(column, heights).dividers[index])
}

/// A chart folded by the hand keeps the boundary the press found, not the
/// floor the drag passed on its way: an expand opens it there.
#[test]
fn a_fold_by_hand_keeps_the_boundary_of_the_press() {
    use crate::canvas::Hand;
    let column = CanvasRect::new(0.0, 40.0, 600.0, 900.0);
    let mut stack = stack(2);
    stack.heights = vec![PaneWidth::Manual(0.6), PaneWidth::Manual(0.4)];
    let pressed = boundary(column, &stack.heights, 0);
    stack.hand(0, Hand::of([true, true, false], 0.0), pressed);
    for _ in 0..12 {
        let at = boundary(column, &stack.heights, 0);
        let wanted = stack.hand(0, Hand::of([false, true, false], -60.0), at);
        let dividers = carve(column, &stack.heights).dividers().to_vec();
        let (_, wanted) = wanted.expect("the hand moved");
        stack
            .resize(0, wanted, column, &dividers, FOOTER_PX)
            .unwrap();
    }
    assert!(stack.heights[0].is_collapsed(), "dragged to the top edge");
    stack.expand();
    let opened = boundary(column, &stack.heights, 0);
    assert!((opened - pressed).abs() < 0.01, "{opened} vs {pressed}");
}

/// The stack folds as the canvas model folds its charts: a chart the model
/// rails folds to its rail and its partner fills the rest, one the model
/// opens comes back at the height it had, and the stack folded whole is the
/// column's fold, which leaves the stack as it is.
#[test]
fn the_stack_folds_as_the_model_says() {
    let column = CanvasRect::new(0.0, 40.0, 600.0, 900.0);
    for heights in [
        vec![PaneWidth::Auto; 2],
        vec![PaneWidth::Manual(0.3), PaneWidth::Manual(0.7)],
    ] {
        let mut stack = stack(2);
        stack.heights.clone_from(&heights);
        let open = boundary(column, &stack.heights, 0);
        for (slot, folded) in [(0, [true, false]), (1, [false, true])] {
            stack.follow(&folded);
            assert_eq!(stack.collapsed_slots(), folded);
            let laid = carve(column, &stack.heights);
            assert_eq!(length(laid.panes[slot]), 0.0);
            assert_eq!(length(laid.panes[1 - slot]), column.h);
            stack.follow(&[false, false]);
            assert!(stack.collapsed_slots().iter().all(|folded| !folded));
            let back = boundary(column, &stack.heights, 0);
            assert!((back - open).abs() < 0.01, "{heights:?}: {back} vs {open}");
        }
        stack.follow(&[true, true]);
        assert!(
            stack.collapsed_slots().iter().all(|folded| !folded),
            "whole"
        );
    }
}

/// A chart folded inside a column folded whole is the model's to keep: the
/// stack reads it there while the column is folded and after it reopens,
/// and a layout picked again carries no fold over.
#[test]
fn a_fold_inside_a_folded_column_is_kept_by_the_model() {
    use crate::canvas::{CanvasState, PaneKind, Seats};
    let preset = crate::canvas::preset("stack2+flow").unwrap();
    let mut state = CanvasState::from_preset(preset);
    let mut seats = Seats::default();
    let slots: Vec<_> = (state.tree().panes().into_iter())
        .filter(|(_, kind)| *kind == PaneKind::Time)
        .map(|(slot, _)| slot)
        .collect();
    let mut stack = stack(2);
    let sync = |stack: &mut ContextStack, state: &mut CanvasState, seats: &mut Seats| {
        on_stack(stack, (state, seats, true), |_| ());
    };
    on_stack(&mut stack, (&mut state, &mut seats, true), |stack| {
        stack.restore(&[0.5, 0.5], &[false, true]);
    });
    assert!(state.fold_flow_side(false, true), "the column folds whole");
    sync(&mut stack, &mut state, &mut seats);
    assert_eq!(stack.collapsed_slots(), [false, true]);
    assert_eq!(state.stack_folds(), [false, true]);
    assert!(state.fold_context(false), "the column reopens");
    assert_eq!(
        state.railed().iter().copied().collect::<Vec<_>>(),
        [slots[1]],
        "the read right after says what the window draws"
    );
    sync(&mut stack, &mut state, &mut seats);
    assert_eq!(stack.collapsed_slots(), [false, true]);

    assert!(state.fold_flow_side(false, true));
    state.apply_preset(preset);
    sync(&mut stack, &mut state, &mut seats);
    assert!(state.railed().is_empty());
    assert_eq!(stack.collapsed_slots(), [false, false], "nothing carried");
}

/// Every fold the stack makes lands on the canvas model, on the slot each
/// chart is seated on; a restore by name on the model reopens the chart at
/// the height it had; a layout the column painter does not draw is left to
/// its tree.
#[test]
fn the_stack_and_the_model_hold_one_fold() {
    use crate::canvas::{CanvasState, PaneKind, Seats};
    let preset = crate::canvas::preset("stack2+flow").unwrap();
    let mut state = CanvasState::from_preset(preset);
    let mut seats = Seats::default();
    let slots: Vec<_> = (state.tree().panes().into_iter())
        .filter(|(_, kind)| *kind == PaneKind::Time)
        .map(|(slot, _)| slot)
        .collect();
    let column = CanvasRect::new(0.0, 40.0, 600.0, 900.0);
    let mut stack = stack(0);
    let open = |stack: &mut ContextStack, state: &mut CanvasState| {
        let seats = &mut Seats::default();
        on_stack(stack, (state, seats, true), |stack| stack.at_least(2));
        boundary(column, &stack.heights, 0)
    };
    let was = open(&mut stack, &mut state);
    let fold = |stack: &mut ContextStack| {
        let dividers = carve(column, &stack.heights).dividers().to_vec();
        stack.resize(0, column.bottom(), column, &dividers, FOOTER_PX)
    };
    on_stack(&mut stack, (&mut state, &mut seats, true), fold).unwrap();
    assert_eq!(
        state.railed().iter().copied().collect::<Vec<_>>(),
        [slots[1]]
    );
    assert!(state.restore(slots[1]).unwrap());
    let back = open(&mut stack, &mut state);
    assert!((back - was).abs() < 0.01, "{back} vs {was}");
    assert!(stack.collapsed_slots().iter().all(|folded| !folded));

    let mut tree = CanvasState::from_preset(preset);
    on_stack(&mut stack, (&mut tree, &mut seats, false), fold).unwrap();
    assert!(tree.railed().is_empty(), "the tree's own layouts");
}

/// Three stacked charts, the ones `folded` says dragged shut.
fn three(folded: [bool; 3]) -> ContextStack {
    let mut stack = stack(3);
    stack.heights = vec![PaneWidth::Manual(1.0 / 3.0); 3];
    stack.follow(&folded);
    stack
}

/// A drag of the fold at `grabbed`, pressed `grab` off its line and carried
/// `by`: where the boundary it moved stands against the pointer.
fn drag_fold(stack: &mut ContextStack, column: CanvasRect, grabbed: usize, (grab, by): (f32, f32)) {
    let line = boundary(column, &stack.heights, grabbed);
    let press = crate::canvas::Hand {
        grab,
        ..crate::canvas::Hand::of([true, true, false], 0.0)
    };
    assert_eq!(stack.hand(grabbed, press, line), None);
    let mut moved = None;
    for _ in 0..16 {
        let step = crate::canvas::Hand::of([false, true, false], by / 16.0);
        let Some((index, wanted)) = stack.hand(grabbed, step, line) else {
            continue;
        };
        let dividers = carve(column, &stack.heights).dividers().to_vec();
        stack.resize(index, wanted, column, &dividers, 0.0).unwrap();
        moved = Some(index);
    }
    let at = boundary(column, &stack.heights, moved.expect("the drag moved"));
    assert!(
        (at - (line + grab + by)).abs() < 0.5,
        "{at}: under the pointer"
    );
}

/// One and two folds of a stack of three, in the middle and at an edge: a drag
/// opens the fold nearest the side it is pulled over, its boundary under the
/// pointer wherever on the handle it was pressed, and leaves the other folded.
#[test]
fn a_drag_opens_the_fold_beside_the_side_it_is_pulled_over() {
    let column = CanvasRect::new(0.0, 0.0, 600.0, 1500.0);
    for (folded, grabbed, by, opened) in [
        ([false, true, false], 1, 400.0, [false, false, false]),
        ([false, true, false], 1, -400.0, [false, false, false]),
        ([true, true, false], 1, 600.0, [true, false, false]),
        ([false, true, true], 0, -600.0, [false, false, true]),
    ] {
        let mut stack = three(folded);
        drag_fold(&mut stack, column, grabbed, (7.0, by));
        assert_eq!(stack.collapsed_slots(), opened, "{folded:?} by {by}");
    }
}

/// A chart of a taller stack folded by the hand reopens at the height it had,
/// and the neighbour that grew over it gives exactly that back.
#[test]
fn a_fold_in_a_taller_stack_reopens_at_its_height() {
    let column = CanvasRect::new(0.0, 0.0, 600.0, 1500.0);
    let mut stack = stack(3);
    stack.heights = [0.3, 0.3, 0.4].map(PaneWidth::Manual).to_vec();
    let line = boundary(column, &stack.heights, 0);
    stack.hand(0, crate::canvas::Hand::of([true, true, false], 0.0), line);
    let dividers = carve(column, &stack.heights).dividers().to_vec();
    stack
        .resize(0, column.bottom(), column, &dividers, 0.0)
        .unwrap();
    assert_eq!(stack.collapsed_slots(), [false, true, false]);
    stack.expand();
    for (height, was) in stack.height_shares().into_iter().zip([0.3, 0.3, 0.4]) {
        assert!((height - was).abs() < 1e-4, "{height} was {was}");
    }
}
