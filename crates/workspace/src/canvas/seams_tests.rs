//! The seams between a tree's docked panes and the one resize a drag and a
//! remote caller share.

use super::*;

const AREA: CanvasRect = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
/// The width the literal seam geometry below is written for; a fold that a
/// drag performs is measured against the live [`CANVAS_DIVIDER_PX`].
const DIVIDER: f32 = 4.0;
const EPS: f32 = 1e-3;

fn canvas(id: &str) -> CanvasState {
    CanvasState::from_preset(preset(id).unwrap())
}

fn rect_of(state: &CanvasState, slot: PaneSlot) -> CanvasRect {
    let rects = state.rects(AREA);
    rects.iter().find(|(held, _)| *held == slot).unwrap().1
}

fn root_shares(state: &CanvasState) -> Vec<f32> {
    match state.tree() {
        PaneTree::Split { shares, .. } => shares.to_vec(),
        PaneTree::Pane { .. } => Vec::new(),
    }
}

fn root(index: usize) -> SeamAddress {
    SeamAddress {
        path: Vec::new(),
        index,
    }
}

#[test]
fn two_side_by_side_charts_have_one_vertical_seam_between_their_bands() {
    let state = canvas("charts-2");
    let seams = tree_seams(&state, AREA, DIVIDER);
    assert_eq!(seams.len(), 1);
    let seam = &seams[0];
    assert_eq!(seam.address, root(0));
    assert_eq!(seam.axis, SplitAxis::Row);
    assert!(seam.resizable);
    assert_eq!(seam.rect, CanvasRect::new(798.0, 0.0, 4.0, 900.0));
    // The seam is exactly the gap the bands leave.
    let bands = tree_bands(&state, &mut Seats::default(), AREA, DIVIDER);
    assert_eq!(bands[0].rect.right(), seam.rect.x);
    assert_eq!(bands[1].rect.x, seam.rect.right());
}

#[test]
fn a_grid_lists_its_outer_seam_first_then_each_row_s_inset_by_the_cross_seam() {
    let seams = tree_seams(&canvas("charts-4"), AREA, DIVIDER);
    let read: Vec<_> = seams
        .iter()
        .map(|seam| (seam.address.path.clone(), seam.address.index, seam.axis))
        .collect();
    assert_eq!(
        read,
        vec![
            (vec![], 0, SplitAxis::Column),
            (vec![0], 0, SplitAxis::Row),
            (vec![1], 0, SplitAxis::Row),
        ]
    );
    assert_eq!(seams[0].rect, CanvasRect::new(0.0, 448.0, 1600.0, 4.0));
    assert_eq!(seams[1].rect, CanvasRect::new(798.0, 0.0, 4.0, 448.0));
    assert_eq!(seams[2].rect, CanvasRect::new(798.0, 452.0, 4.0, 448.0));
}

#[test]
fn a_maximized_chart_leaves_no_seam_to_drag() {
    let mut state = canvas("charts-2");
    state.maximize(0).unwrap();
    assert!(tree_seams(&state, AREA, DIVIDER).is_empty());
    assert_eq!(
        state.move_seam(&root(0), 50.0, AREA),
        Err(CanvasRefusal::NoSeam)
    );
}

/// The reopen rule: a seam beside a minimized strip at the split's end never
/// moves (the strip opens from its menu), while a seam beside a rail a drag
/// folded reopens it when dragged back past the threshold, and only a drag
/// does: a nudge between two open charts never reaches a rail.
#[test]
fn a_seam_beside_a_strip_never_moves_but_one_beside_a_rail_reopens_it() {
    let mut state = canvas("charts-3");
    state.minimize(0).unwrap();
    let seams = tree_seams(&state, AREA, DIVIDER);
    assert_eq!(seams.len(), 2);
    assert!(!seams[0].resizable, "beside the folded strip");
    assert!(seams[1].resizable, "between the two open charts");
    assert_eq!(seams[0].rail, None, "a strip is no rail");
    assert_eq!(
        state.move_seam(&root(0), 50.0, AREA),
        Err(CanvasRefusal::NoSeam)
    );
    assert_eq!(state.move_seam(&root(1), 50.0, AREA), Ok(true));

    let mut state = canvas("charts-3");
    drag(&mut state, &root(0), -AREA.w);
    let seams = tree_seams(&state, AREA, DIVIDER);
    assert!(seams[0].resizable, "beside the rail, it reopens it");
    assert_eq!(seams[0].rail, Some(0), "the fold beside the seam");
    assert_eq!(
        state.move_seam(&root(0), 200.0, AREA),
        Err(CanvasRefusal::NoSeam),
        "a nudge never reopens a rail"
    );
    drag(&mut state, &root(0), COLLAPSE_AT_PX / 2.0);
    assert!(
        state.railed().contains(&0),
        "short of the threshold: still a rail"
    );
    drag(&mut state, &root(0), 300.0);
    assert!(state.railed().is_empty() && state.minimized().is_empty());
    let reopened = rect_of(&state, 0).w;
    assert!(
        (reopened - 300.0).abs() < 1.0,
        "it opens under the pointer, as the column painter's rail does: {reopened}"
    );
}

/// One hand drag of `seam` by `by` points, pressed and released, in sixteen
/// frames: travel adds up from the press, never lost against a floor.
fn drag(state: &mut CanvasState, seam: &SeamAddress, by: f32) {
    let mut held = None;
    for _ in 0..16 {
        state
            .step_seam_drag(&mut held, (seam, by / 16.0, false), AREA)
            .unwrap();
    }
}

/// The window's hand on `seam`'s handle: a press, sixteen moves adding up
/// to `by` points along the split, a release.
fn hand_drag(state: &mut CanvasState, seam: &SeamAddress, by: f32) {
    hand_moves(state, seam, &[by / 16.0; 16]);
}

/// The window's hand on `seam`'s handle: a press, a frame for each of
/// `moves` along the split, a release.
fn hand_moves(state: &mut CanvasState, seam: &SeamAddress, moves: &[f32]) {
    use crate::canvas::Hand;
    let mut held = None;
    state.seam_hand(&mut held, (seam, Hand::of([true, true, false], 0.0)), AREA);
    for delta in moves {
        let step = Hand::of([false, true, false], *delta);
        state.seam_hand(&mut held, (seam, step), AREA);
    }
    state.seam_hand(&mut held, (seam, Hand::of([false, false, true], 0.0)), AREA);
}

/// "3 charts" with its middle chart dragged shut to the right by the
/// first seam: the rail, and the outer charts' widths.
fn middle_railed() -> CanvasState {
    let mut state = canvas("charts-3");
    drag(&mut state, &root(0), AREA.w);
    state
}

fn widths(state: &CanvasState) -> [f32; 3] {
    let panes = state.tree().panes();
    [0, 1, 2].map(|at| rect_of(state, panes[at].0).w)
}

/// A hand's jitter does not pick a middle rail's seam: 1 px back, then a
/// drag forward, opens it forward, the chart before it untouched.
#[test]
fn a_middle_rail_picks_its_seam_past_a_jitter() {
    let mut state = middle_railed();
    let before = widths(&state);
    let mut moves = vec![-1.0];
    moves.extend([300.0 / 16.0; 16]);
    hand_moves(&mut state, &root(1), &moves);
    assert!(state.railed().is_empty(), "open");
    let after = widths(&state);
    assert!(
        (after[0] - before[0]).abs() < EPS,
        "forward: {before:?} -> {after:?}"
    );
    assert!(
        after[2] < before[2] - 100.0,
        "the chart after gave the room: {after:?}"
    );
}

/// A mostly diagonal drag moves little along the split: its seam is picked
/// by the sign of the travel along it once that passes the pick, every
/// point of it applied.
#[test]
fn a_middle_rail_picks_by_the_travel_along_its_split() {
    let mut state = middle_railed();
    let before = widths(&state);
    let mut moves = vec![1.0, -2.0, -2.0];
    moves.extend([-300.0 / 16.0; 16]);
    hand_moves(&mut state, &root(1), &moves);
    assert!(state.railed().is_empty(), "open");
    let after = widths(&state);
    assert!(
        (after[2] - before[2]).abs() < EPS,
        "backward: {before:?} -> {after:?}"
    );
    let opened = after[1] - before[1];
    assert!(
        (opened - 303.0).abs() < 1.0,
        "every point applied: {opened}"
    );
}

/// A press let go before its travel reaches the pick changes nothing.
#[test]
fn a_middle_rail_pressed_and_let_go_short_of_the_pick_stays() {
    let mut state = middle_railed();
    let before = state.clone();
    hand_moves(&mut state, &root(1), &[1.0, 1.0]);
    assert_eq!(state, before);
}

/// A rail with an open chart on both sides opens by a drag either way,
/// whichever of its two seams the press landed on, however it was folded:
/// the first move picks the seam on that side, backward the one before it,
/// forward the one after.
#[test]
fn a_middle_rail_opens_by_a_drag_either_way_from_either_seam() {
    for (fold, by) in [(0, AREA.w), (1, -AREA.w)] {
        for grabbed in [0, 1] {
            for way in [-300.0, 300.0] {
                let mut state = canvas("charts-3");
                drag(&mut state, &root(fold), by);
                let middle = state.tree().panes()[1].0;
                assert!(
                    state.railed().contains(&middle),
                    "{fold}: the middle folded"
                );
                hand_drag(&mut state, &root(grabbed), way);
                let case = format!("folded by seam {fold}, grabbed by seam {grabbed}, moved {way}");
                assert!(state.railed().is_empty(), "{case}: open");
            }
        }
    }
}

/// With a minimized strip between a middle rail and the chart before it,
/// the first move still picks the side: the seam beside the strip and the
/// seam after the rail each open it, either way.
#[test]
fn a_middle_rail_beside_a_strip_opens_by_a_drag_either_way() {
    let row = |index| SeamAddress {
        path: vec![0],
        index,
    };
    for grabbed in [1, 2] {
        for way in [-200.0, 200.0] {
            let mut state = canvas("charts-7");
            let top: Vec<PaneSlot> = state.tree().panes()[..4]
                .iter()
                .map(|(slot, _)| *slot)
                .collect();
            state.minimize(top[1]).unwrap();
            drag(&mut state, &row(1), AREA.w);
            assert!(state.railed().contains(&top[2]), "the third chart folded");
            hand_drag(&mut state, &row(grabbed), way);
            let case = format!("grabbed by seam {grabbed}, moved {way}");
            assert!(state.railed().is_empty(), "{case}: open");
            assert!(
                state.minimized().contains(&top[1]),
                "{case}: the strip stays"
            );
        }
    }
}

/// Every split's shares, depth first.
fn all_shares(node: &PaneTree, out: &mut Vec<f32>) {
    if let PaneTree::Split {
        children, shares, ..
    } = node
    {
        out.extend(shares.iter());
        children.iter().for_each(|child| all_shares(child, out));
    }
}

fn shares_of(state: &CanvasState) -> Vec<f32> {
    let mut out = Vec::new();
    all_shares(state.tree(), &mut out);
    out
}

fn along(rect: CanvasRect, axis: SplitAxis) -> f32 {
    match axis {
        SplitAxis::Row => rect.w,
        SplitAxis::Column => rect.h,
    }
}

/// Each child's extent along the split at `seam`'s path.
fn extents(state: &CanvasState, seam: &SeamAddress) -> Vec<f32> {
    let Some(PaneTree::Split { axis, children, .. }) =
        super::seams::node_at(state.tree(), &seam.path)
    else {
        panic!("{seam:?} names a split");
    };
    let rects = state.rects(AREA);
    (children.iter())
        .map(|child| along(super::seams::bounds(child, &rects), *axis))
        .collect()
}

/// The first pane of the child at `index` of `seam`'s split.
fn first_slot(state: &CanvasState, seam: &SeamAddress, index: usize) -> PaneSlot {
    let Some(PaneTree::Split { children, .. }) = super::seams::node_at(state.tree(), &seam.path)
    else {
        panic!("{seam:?} names a split");
    };
    children[index].panes()[0].0
}

/// Drag every seam of `state` the whole canvas each way and back, checking
/// the fold, the fill and the way back; `case` names it in a failure.
fn every_seam_folds_and_comes_back(state: &CanvasState, case: &str) {
    for seam in tree_seams(state, AREA, DIVIDER) {
        let name = format!("{case} {:?}", seam.address);
        let whole = along(AREA, seam.axis);
        let (index, before) = (seam.address.index, extents(state, &seam.address));
        for (by, folded) in [(whole, index + 1), (-whole, index)] {
            let (kept, mut live) = (index + index + 1 - folded, state.clone());
            let mut held = None;
            for _ in 0..16 {
                let step = (&seam.address, by / 16.0, false);
                live.step_seam_drag(&mut held, step, AREA).unwrap();
            }
            let rails = tree_rails(&live, AREA, CANVAS_DIVIDER_PX);
            assert_eq!(rails.len(), 1, "{name} by {by}: one rail");
            let rail = &rails[0].rail;
            assert_eq!(rail.flat, seam.axis == SplitAxis::Column, "{name}");
            assert_eq!(
                rail.slots[0],
                first_slot(state, &seam.address, folded),
                "{name}: the far side"
            );
            let after = extents(&live, &seam.address);
            assert!(after[folded] < EPS, "{name} by {by}: no width, {after:?}");
            let pair = before[index] + before[index + 1];
            assert!(
                (after[kept] + after[folded] - pair).abs() < EPS,
                "{name} by {by}: the other side fills the rest: {before:?} -> {after:?}"
            );
            for other in (0..before.len()).filter(|at| *at != index && *at != index + 1) {
                assert!(
                    (after[other] - before[other]).abs() < EPS,
                    "{name}: {other} kept"
                );
            }
            for _ in 0..16 {
                let step = (&seam.address, -by / 16.0, false);
                live.step_seam_drag(&mut held, step, AREA).unwrap();
            }
            assert!(live.railed().is_empty(), "{name} by {by}: back open");
            let (was, now) = (shares_of(state), shares_of(&live));
            assert!(
                was.iter().zip(&now).all(|(a, b)| (a - b).abs() < 1e-5),
                "{name} by {by}: the pre-drag shares, {was:?} -> {now:?}"
            );
        }
    }
}

/// Every seam of every layout folds the side it is dragged towards to one
/// rail, as "2 stack + Flow" does, and gives it back on the way back: as
/// laid out, with a floating chart added, and after a minimize and restore.
#[test]
fn every_seam_of_every_layout_folds_to_one_rail_and_reopens() {
    for preset in LAYOUT_PRESETS {
        let state = CanvasState::from_preset(preset);
        every_seam_folds_and_comes_back(&state, preset.id);
        let mut floated = state.clone();
        if floated.add(PaneKind::Time, AREA).is_ok() {
            every_seam_folds_and_comes_back(&floated, &format!("{} + float", preset.id));
        }
        let mut restored = state.clone();
        let slot = restored.tree().panes()[0].0;
        if restored.minimize(slot).is_ok() {
            restored.restore(slot).unwrap();
            every_seam_folds_and_comes_back(&restored, &format!("{} restored", preset.id));
        }
    }
}

/// The 2x2 grid of "4 TF + Flow", dragged shut, is one rail, not four strips
/// end to end; no seam inside it is listed, and the seam beside it carries it.
#[test]
fn a_folded_grid_is_one_rail_wide() {
    let mut state = canvas("grid4+flow");
    drag(&mut state, &root(0), -AREA.w);
    assert_eq!(state.railed().len(), 4, "every chart of the grid folded");
    let rails = tree_rails(&state, AREA, CANVAS_DIVIDER_PX);
    assert_eq!(rails.len(), 1);
    assert_eq!(rails[0].rail.slots, [0, 1, 2, 3]);
    assert_eq!(rails[0].rail.line.h, AREA.h);
    let seams = tree_seams(&state, AREA, CANVAS_DIVIDER_PX);
    assert_eq!(seams.len(), 1, "no seam inside the rail");
    assert_eq!(seams[0].rail, Some(0));
    let flow = rect_of(&state, 4);
    assert_eq!((flow.x, flow.w), (0.0, AREA.w), "nothing at the edge");
    let bands = tree_bands(&state, &mut Seats::default(), AREA, CANVAS_DIVIDER_PX);
    assert!(bands.iter().filter(|band| band.railed).count() == 4);
}

/// Where a closed price axis ends at it a seam is grabbed from its line, its
/// whole length, a few points into the chart past it and none into the strip; a
/// strip elsewhere costs it nothing.
#[test]
fn a_seam_beside_a_closed_price_axis_reaches_only_past_its_line() {
    let seams = tree_seams(&canvas("charts-2"), AREA, DIVIDER);
    let line = seams[0].rect;
    let strip = |right: f32, y: f32| CanvasRect::new(right - 5.0, y, 5.0, 300.0);
    let whole = CanvasRect::new(792.0, 0.0, 16.0, 900.0);
    let past = CanvasRect::new(line.x, 0.0, line.w + 5.0, 900.0);
    for (name, strip, grab) in [
        ("at the line", strip(line.x, 50.0), past),
        ("a point short of it", strip(line.x - 1.0, 50.0), past),
        ("at the canvas's edge", strip(AREA.w, 50.0), whole),
        ("past the seam's end", strip(line.x, AREA.h), whole),
    ] {
        assert_eq!(seams[0].grab(6.0, &[strip]), grab, "{name}");
    }
}

/// The painted split is a hairline in every preset, upright and flat.
#[test]
fn every_preset_splits_its_charts_by_a_hairline() {
    for preset in LAYOUT_PRESETS {
        for seam in tree_seams(&canvas(preset.id), AREA, CANVAS_DIVIDER_PX) {
            let thick = seam.rect.w.min(seam.rect.h);
            assert!(thick <= 1.0, "{}: a split {thick} px wide", preset.id);
        }
    }
}

/// Where a top to bottom seam meets an upright one, the upright one takes the
/// press: it is laid last, whichever split holds the other.
#[test]
fn an_upright_seam_wins_the_crossing_with_a_flat_one() {
    for id in ["charts-4", "stack2+flow"] {
        let seams = seams_to_press(&canvas(id), AREA, DIVIDER);
        let upright: Vec<_> = (seams.iter())
            .map(|seam| seam.axis == SplitAxis::Row)
            .collect();
        assert!(!upright[0] && upright.is_sorted(), "{id}: {upright:?}");
        assert!(upright.contains(&true), "{id}: both kinds");
    }
}

/// A fold at the canvas's edge is grabbed over its whole press width from that
/// edge into the open chart.
#[test]
fn a_fold_at_the_edge_is_grabbed_over_its_press_width() {
    let mut state = canvas("charts-2");
    let open = tree_seams(&state, AREA, DIVIDER)[0].clone();
    assert_eq!(
        open.grab(6.0, &[]),
        CanvasRect::new(792.0, 0.0, 16.0, 900.0)
    );
    drag(&mut state, &root(0), AREA.w);
    let rail = tree_rails(&state, AREA, DIVIDER)[0].rail.clone();
    assert_eq!(rail.reach, [true, false]);
    let grab = rail.press(AREA);
    assert_eq!(grab.right(), AREA.w);
    assert!((grab.w - COLLAPSED_HIT_PX).abs() < EPS, "{grab:?}");
}

/// A restore by call opens a rail at the shares the drag found it at, and a
/// maximize opens it too.
#[test]
fn a_restore_opens_a_rail_at_its_pre_drag_shares() {
    let mut state = canvas("time+flow");
    state.move_seam(&root(0), 200.0, AREA).unwrap();
    let before = root_shares(&state);
    drag(&mut state, &root(0), AREA.w);
    assert_eq!(
        state.mode(1),
        Some(PaneMode::Minimized),
        "folded, as a reader sees it"
    );
    assert_eq!(state.restore(1), Ok(true));
    let after = root_shares(&state);
    assert!((before[0] - after[0]).abs() < 1e-5 && (before[1] - after[1]).abs() < 1e-5);
    drag(&mut state, &root(0), -AREA.w);
    assert_eq!(state.maximize(0), Ok(true));
    assert_eq!(state.mode(0), Some(PaneMode::Maximized));
    assert_eq!(state.restore(0), Ok(true), "back from maximized");
    assert!(state.railed().contains(&0), "folded, as it was before");
    assert_eq!(state.restore(0), Ok(true), "a second restore opens it");
    assert!(state.railed().is_empty() && state.minimized().is_empty());
}

/// The collapse calls fold the flow pane or the charts beside it on a tree
/// the column painter does not draw; the two never fold together.
#[test]
fn the_collapse_calls_fold_either_side_of_the_flow_pane() {
    let mut state = canvas("time+time+flow");
    assert_eq!(state.flow_side_folds(), (false, false));
    assert!(state.fold_flow_side(true, true), "the flow folds");
    assert_eq!(state.flow_side_folds(), (false, true));
    assert!(
        !state.fold_flow_side(true, true),
        "a repeat changes nothing"
    );
    assert!(
        state.fold_flow_side(false, true),
        "the charts fold, the flow opens"
    );
    assert_eq!(state.flow_side_folds(), (true, false));
    assert_eq!(state.railed().len(), 2);
    let flow = rect_of(&state, 2);
    assert_eq!(flow.w, AREA.w);
    assert!(state.fold_flow_side(false, false));
    assert_eq!(state.flow_side_folds(), (false, false));
    assert_eq!(state, canvas("time+time+flow"), "back as laid out");
    let mut alone = canvas("charts-2");
    assert!(
        !alone.fold_flow_side(true, true),
        "no flow pane, nothing to fold"
    );
    let mut strip = canvas("time+flow");
    strip.minimize(0).unwrap();
    assert!(
        !strip.fold_flow_side(true, true),
        "the last open chart stays open"
    );
}

/// A rail is saved with the canvas and read back as itself.
#[test]
fn a_rail_survives_a_save() {
    let mut state = canvas("stack3+flow");
    drag(&mut state, &root(0), -AREA.w);
    assert_eq!(state.railed().len(), 3);
    let back: CanvasState = toml::from_str(&toml::to_string(&state).unwrap()).unwrap();
    assert_eq!(back, state);
    assert!(!back.numbered_as(preset("stack3+flow").unwrap()));
}

#[test]
fn dragging_a_seam_moves_the_boundary_and_keeps_the_shares_sum() {
    let mut state = canvas("charts-2");
    let before: f32 = root_shares(&state).iter().sum();
    assert_eq!(state.move_seam(&root(0), 100.0, AREA), Ok(true));
    assert!((rect_of(&state, 0).w - 900.0).abs() < EPS);
    assert!((rect_of(&state, 1).w - 700.0).abs() < EPS);
    let after: f32 = root_shares(&state).iter().sum();
    assert!((before - after).abs() < 1e-5, "{before} became {after}");
    assert_eq!(state.preset().unwrap().id, "charts-2", "still the layout");
    assert_eq!(state.move_seam(&root(0), 0.0, AREA), Ok(false), "no move");
}

#[test]
fn a_seam_stops_where_a_neighbour_keeps_its_minimum_extent() {
    let mut state = canvas("charts-2");
    assert_eq!(state.move_seam(&root(0), 10_000.0, AREA), Ok(true));
    assert!((rect_of(&state, 1).w - MIN_TREE_PANE_PX).abs() < EPS);
    assert_eq!(state.move_seam(&root(0), 10_000.0, AREA), Ok(false));
    assert_eq!(state.move_seam(&root(0), -10_000.0, AREA), Ok(true));
    assert!((rect_of(&state, 0).w - MIN_TREE_PANE_PX).abs() < EPS);
}

#[test]
fn a_nested_split_keeps_the_minimum_for_each_pane_along_the_axis() {
    let saved = r#"
next_slot = 3
[tree]
node = "split"
axis = "row"
shares = [1.0, 1.0]
[[tree.children]]
node = "pane"
slot = 0
kind = "time"
[[tree.children]]
node = "split"
axis = "row"
shares = [1.0, 1.0]
[[tree.children.children]]
node = "pane"
slot = 1
kind = "time"
[[tree.children.children]]
node = "pane"
slot = 2
kind = "time"
"#;
    let mut state: CanvasState = toml::from_str(saved).unwrap();
    assert_eq!(state.move_seam(&root(0), 10_000.0, AREA), Ok(true));
    let right = rect_of(&state, 1).w + rect_of(&state, 2).w;
    assert!((right - 2.0 * MIN_TREE_PANE_PX).abs() < EPS, "{right}");
}

#[test]
fn an_address_the_tree_does_not_hold_is_refused() {
    let mut state = canvas("charts-2");
    assert_eq!(
        state.move_seam(&root(1), 10.0, AREA),
        Err(CanvasRefusal::NoSeam)
    );
    let deep = SeamAddress {
        path: vec![0],
        index: 0,
    };
    assert_eq!(
        state.move_seam(&deep, 10.0, AREA),
        Err(CanvasRefusal::NoSeam)
    );
    assert_eq!(CanvasRefusal::NoSeam.code(), "canvas.no_seam");
}

#[test]
fn the_same_drags_give_the_same_tree_bit_for_bit() {
    let drag = |state: &mut CanvasState| {
        for delta in [37.5, -12.25, 400.0, -3.0] {
            state.move_seam(&root(0), delta, AREA).unwrap();
        }
    };
    let (mut one, mut two) = (canvas("charts-3"), canvas("charts-3"));
    drag(&mut one);
    drag(&mut two);
    let bits = |state: &CanvasState| -> Vec<u32> {
        root_shares(state).iter().map(|s| s.to_bits()).collect()
    };
    assert_eq!(bits(&one), bits(&two));
}

#[test]
fn a_pane_share_is_set_along_the_named_axis_and_read_back() {
    let mut state = canvas("charts-2");
    assert_eq!(state.resize_pane(0, SplitAxis::Row, 0.7, AREA), Ok(true));
    assert!((state.pane_share(0, SplitAxis::Row, AREA).unwrap() - 0.7).abs() < 1e-5);
    assert!((rect_of(&state, 0).w - 1120.0).abs() < EPS);
    // The last child moves the seam before it.
    assert_eq!(state.resize_pane(1, SplitAxis::Row, 0.25, AREA), Ok(true));
    assert!((state.pane_share(1, SplitAxis::Row, AREA).unwrap() - 0.25).abs() < 1e-5);
    assert_eq!(
        state.resize_pane(1, SplitAxis::Row, 0.25, AREA),
        Ok(false),
        "a repeat changes nothing"
    );
    // Held to the minimum extent, like a drag.
    assert_eq!(state.resize_pane(0, SplitAxis::Row, 0.01, AREA), Ok(true));
    assert!((rect_of(&state, 0).w - MIN_TREE_PANE_PX).abs() < EPS);
    assert_eq!(state.pane_share(0, SplitAxis::Column, AREA), None);
}

#[test]
fn a_pane_share_names_the_nearest_split_along_its_axis() {
    let mut state = canvas("charts-4");
    assert_eq!(state.resize_pane(3, SplitAxis::Column, 0.6, AREA), Ok(true));
    // Slot 3's row took 60 % of the height, slot 2 with it.
    assert!((state.pane_share(2, SplitAxis::Column, AREA).unwrap() - 0.6).abs() < 1e-5);
    assert!((state.pane_share(0, SplitAxis::Column, AREA).unwrap() - 0.4).abs() < 1e-5);
    assert!((state.pane_share(3, SplitAxis::Row, AREA).unwrap() - 0.5).abs() < 1e-5);
}

#[test]
fn a_pane_resize_is_refused_with_a_stable_reason() {
    let mut state = canvas("charts-2");
    assert_eq!(
        state.resize_pane(0, SplitAxis::Column, 0.5, AREA),
        Err(CanvasRefusal::NoSeam),
        "no split lays the panes top to bottom"
    );
    assert_eq!(
        state.resize_pane(99, SplitAxis::Row, 0.5, AREA),
        Err(CanvasRefusal::UnknownPane(99))
    );
    let slot = state.add(PaneKind::Time, AREA).unwrap();
    assert_eq!(
        state.resize_pane(slot, SplitAxis::Row, 0.5, AREA),
        Err(CanvasRefusal::NotDocked(slot))
    );
    let mut lone = canvas("time");
    assert_eq!(
        lone.resize_pane(0, SplitAxis::Row, 0.5, AREA),
        Err(CanvasRefusal::NoSeam)
    );
}

#[test]
fn resized_shares_survive_a_save_and_read_as_a_change() {
    let saved = canvas("charts-2");
    let mut live = saved.clone();
    live.move_seam(&root(0), 120.0, AREA).unwrap();
    assert!(
        !live.numbered_as(preset("charts-2").unwrap()),
        "saved whole"
    );
    assert_ne!(signal(&saved), signal(&live), "the recipe signal moves");
    let saved = toml::to_string(&live).unwrap();
    let back: CanvasState = toml::from_str(&saved).unwrap();
    assert_eq!(back, live);
    assert!((rect_of(&back, 0).w - 920.0).abs() < EPS);
}

#[test]
fn a_split_with_no_children_has_no_seam_and_does_not_panic() {
    let saved = r#"
next_slot = 0
[tree]
node = "split"
axis = "row"
shares = []
children = []
"#;
    let state: CanvasState = toml::from_str(saved).unwrap();
    assert!(tree_seams(&state, AREA, DIVIDER).is_empty());
}

#[test]
fn a_pair_narrower_than_both_minimums_is_refused_with_a_stable_reason() {
    let narrow = CanvasRect::new(0.0, 0.0, 2.0 * MIN_TREE_PANE_PX - 1.0, 900.0);
    let mut state = canvas("charts-2");
    let before = root_shares(&state);
    assert_eq!(
        state.move_seam(&root(0), 10.0, narrow),
        Err(CanvasRefusal::NoRoom)
    );
    assert_eq!(
        state.resize_pane(0, SplitAxis::Row, 0.6, narrow),
        Err(CanvasRefusal::NoRoom)
    );
    assert_eq!(root_shares(&state), before, "nothing moved");
    assert_eq!(CanvasRefusal::NoRoom.code(), "canvas.no_room");
}

#[test]
fn a_pair_exactly_as_wide_as_both_minimums_never_panics_on_rounding() {
    // At 240 px some shares round the low bound past the high one.
    let snug = CanvasRect::new(0.0, 0.0, 2.0 * MIN_TREE_PANE_PX, 900.0);
    for step in 1..4000_u16 {
        let half = f32::from(step) * 0.000_25;
        let mut state = canvas("charts-2");
        if let PaneTree::Split { shares, .. } = state.tree_mut() {
            shares.to_mut().copy_from_slice(&[half, half]);
        }
        let moved = state.move_seam(&root(0), 7.0, snug);
        assert!(moved.is_ok(), "{half}: {moved:?}");
        let shares = root_shares(&state);
        assert!((shares[0] + shares[1] - 2.0 * half).abs() < EPS, "{half}");
    }
}

#[test]
fn a_resize_trades_with_the_neighbour_whose_seam_moves_as_a_drag_does() {
    let mut state = canvas("charts-3");
    state.minimize(2).unwrap();
    let seams = tree_seams(&state, AREA, DIVIDER);
    assert!(seams[0].resizable && !seams[1].resizable, "only 0|1 drags");
    assert_eq!(state.resize_pane(1, SplitAxis::Row, 0.5, AREA), Ok(true));
    assert!((rect_of(&state, 1).w - 800.0).abs() < EPS, "half the row");
    assert_eq!(rect_of(&state, 2).w, MINIMIZED_STRIP_PX, "the strip held");
    assert!((state.pane_share(1, SplitAxis::Row, AREA).unwrap() - 0.5).abs() < 1e-5);
    assert_eq!(
        state.resize_pane(2, SplitAxis::Row, 0.5, AREA),
        Err(CanvasRefusal::NoSeam),
        "a folded chart is pinned"
    );
    let mut first = canvas("charts-3");
    first.minimize(1).unwrap();
    assert_eq!(
        first.resize_pane(0, SplitAxis::Row, 0.5, AREA),
        Ok(true),
        "it trades across the folded strip with the next open chart"
    );
    assert!((rect_of(&first, 0).w - 800.0).abs() < EPS, "half the row");
    assert_eq!(rect_of(&first, 1).w, MINIMIZED_STRIP_PX, "the strip held");
    assert_eq!(
        first.resize_pane(1, SplitAxis::Row, 0.5, AREA),
        Err(CanvasRefusal::NoSeam),
        "a folded chart is still pinned"
    );
}

#[test]
fn a_seam_beside_a_middle_strip_still_resizes_its_open_neighbours() {
    let mut state = canvas("charts-3");
    state.minimize(1).unwrap();
    let (first, strip, last) = (rect_of(&state, 0), rect_of(&state, 1), rect_of(&state, 2));
    let seams = tree_seams(&state, AREA, DIVIDER);
    assert!(
        seams.iter().all(|seam| seam.resizable),
        "each seam pairs across the strip"
    );
    assert_eq!(state.move_seam(&root(0), 50.0, AREA), Ok(true));
    assert!((rect_of(&state, 0).w - (first.w + 50.0)).abs() < EPS);
    assert!((rect_of(&state, 2).w - (last.w - 50.0)).abs() < EPS);
    assert_eq!(rect_of(&state, 1).w, MINIMIZED_STRIP_PX, "the strip held");
    assert!(
        (rect_of(&state, 1).x - (strip.x + 50.0)).abs() < EPS,
        "and slid along"
    );
    assert_eq!(state.move_seam(&root(1), -50.0, AREA), Ok(true));
    assert!((rect_of(&state, 0).w - first.w).abs() < EPS, "back again");
}

#[test]
fn a_pane_share_reads_what_the_screen_shows() {
    let mut state = canvas("charts-2");
    state.minimize(1).unwrap();
    let strip = MINIMIZED_STRIP_PX / AREA.w;
    assert!((state.pane_share(1, SplitAxis::Row, AREA).unwrap() - strip).abs() < 1e-6);
    assert!((state.pane_share(0, SplitAxis::Row, AREA).unwrap() - (1.0 - strip)).abs() < 1e-6);
    let mut state = canvas("charts-2");
    state.maximize(0).unwrap();
    assert_eq!(
        state.pane_share(0, SplitAxis::Row, AREA),
        None,
        "a maximized chart covers the canvas, in no split"
    );
    assert_eq!(state.pane_share(1, SplitAxis::Row, AREA), None, "hidden");
}

#[test]
fn a_drag_and_a_call_to_the_same_boundary_store_the_same_shares() {
    let (mut dragged, mut called) = (canvas("charts-2"), canvas("charts-2"));
    dragged.move_seam(&root(0), 160.0, AREA).unwrap();
    called.resize_pane(0, SplitAxis::Row, 0.6, AREA).unwrap();
    let (one, two) = (root_shares(&dragged), root_shares(&called));
    assert!((one[0] - two[0]).abs() < 1e-6 && (one[1] - two[1]).abs() < 1e-6);
}

/// The column painter's split and the tree's row share are one number: the
/// painter drawing writes it, the other reads it, a fold or a float keeps it,
/// and a tree no longer laid out as the layout is left alone.
#[test]
fn the_column_split_mirrors_the_tree_share() {
    let time_flow = preset("time+flow").unwrap();
    let mut state = CanvasState::from_preset(time_flow);
    let mut split = 0.4;
    assert!(
        !state.mirror_split(time_flow, &mut split, true),
        "already one"
    );
    split = 0.25;
    assert!(state.mirror_split(time_flow, &mut split, true));
    assert_eq!(state.preset(), Some(time_flow), "still the layout");
    assert!((state.pane_share(0, SplitAxis::Row, AREA).unwrap() - 0.25).abs() < 1e-4);
    state.minimize(0).unwrap();
    let mut read = 0.9;
    assert!(state.mirror_split(time_flow, &mut read, false));
    assert!(
        (read - 0.25).abs() < 1e-6,
        "a fold keeps the stored share: {read}"
    );
    state.restore(0).unwrap();
    assert_eq!(
        CanvasState::from_preset_split(time_flow, Some(0.25)),
        state,
        "a save keeping the name and the split rebuilds the tree"
    );
    assert_eq!(
        CanvasState::from_preset_split(time_flow, None),
        CanvasState::from_preset(time_flow)
    );
    let fresh = CanvasState::from_preset(time_flow);
    assert_eq!(
        fresh.saved_form(time_flow, 0.35, true),
        None,
        "rebuilt from name and split"
    );
    assert_eq!(state.saved_form(time_flow, 0.25, true), None);
    let mut folded = state.clone();
    folded.minimize(0).unwrap();
    assert_eq!(
        folded.saved_form(time_flow, 0.25, false),
        Some(folded.clone())
    );

    let stacked = preset("stack2+flow").unwrap();
    let mut state = CanvasState::from_preset(stacked);
    let mut split = 0.3;
    assert!(state.mirror_split(stacked, &mut split, true));
    assert!((state.pane_share(1, SplitAxis::Row, AREA).unwrap() - 0.3).abs() < 1e-4);
    let mut other = 0.5;
    assert!(
        !state.mirror_split(time_flow, &mut other, false),
        "another layout's tree is not this split"
    );
    assert_eq!(other, 0.5);
}

/// A save naming a rail on a pane the tree lost, or leaving no pane open, is
/// healed as it is read, so a column layout is never kept on the tree.
#[test]
fn a_stale_rail_in_a_save_is_healed_on_load() {
    let mut state = canvas("time+flow");
    assert!(state.fold_flow_side(true, true));
    let saved = toml::to_string(&state).unwrap();
    let stale = saved.replace("railed = [1]", "railed = [1, 9]");
    assert_ne!(stale, saved, "the save names its rail");
    let back: CanvasState = toml::from_str(&stale).unwrap();
    assert_eq!(back.railed().iter().copied().collect::<Vec<_>>(), vec![1]);
    assert_eq!(back.minimized().len(), 0, "a rail needs no strip");
    assert!(back.column_painted(preset("time+flow").unwrap(), true));
    let everything = saved.replace("railed = [1]", "railed = [0, 1]");
    let back: CanvasState = toml::from_str(&everything).unwrap();
    assert!(
        back.railed().is_empty(),
        "no pane left open: the rail is dropped"
    );
}

/// A chart minimized from its menu inside a node a drag folds comes back a
/// strip when the node reopens, never open.
#[test]
fn a_menu_strip_inside_a_folded_node_comes_back_a_strip() {
    let mut state = canvas("grid4+flow");
    state.minimize(1).unwrap();
    let mut held = None;
    let seam = root(0);
    for by in [-AREA.w, AREA.w] {
        let pressed = held.is_none();
        state
            .step_seam_drag(&mut held, (&seam, by, pressed), AREA)
            .unwrap();
        if by < 0.0 {
            assert_eq!(state.railed().len(), 4, "the grid folded whole");
        }
    }
    assert!(state.railed().is_empty(), "the grid reopened");
    assert_eq!(
        state.mode(1),
        Some(PaneMode::Minimized),
        "chart 1 is a strip again"
    );
    assert_eq!(rect_of(&state, 1).w, MINIMIZED_STRIP_PX);
    assert_eq!(state.mode(0), Some(PaneMode::Docked));
}

/// Rails wider than a narrow canvas never leave a chart a negative extent.
#[test]
fn rails_wider_than_the_canvas_never_go_negative() {
    let mut state = canvas("time+time+flow");
    assert!(state.fold_flow_side(false, true));
    let narrow = CanvasRect::new(0.0, 0.0, 20.0, 900.0);
    for (slot, rect) in state.rects(narrow) {
        assert!(rect.w >= 0.0, "{slot}: {rect:?}");
        assert!(rect.x + rect.w <= narrow.w + EPS, "{slot}: {rect:?}");
    }
}

/// A restore by call gives the pair a drag folded the shares it had at the
/// press, and the split's other children keep theirs: in splits of three and
/// of four children, every seam, each way.
#[test]
fn a_restore_gives_the_pair_its_shares_back_and_leaves_the_others() {
    for (id, path) in [
        ("charts-3", vec![]),
        ("time+time+flow", vec![]),
        ("stack3+flow", vec![0]),
        ("charts-7", vec![0]),
        ("charts-8", vec![1]),
    ] {
        let state = canvas(id);
        let Some(PaneTree::Split { children, .. }) = super::seams::node_at(state.tree(), &path)
        else {
            panic!("{id} {path:?} names a split");
        };
        assert!(children.len() >= 3, "{id}: three children or more");
        let seams = tree_seams(&state, AREA, DIVIDER).into_iter();
        for seam in seams.filter(|seam| seam.address.path == path) {
            let whole = along(AREA, seam.axis);
            for by in [whole, -whole] {
                let name = format!("{id} {:?} by {by}", seam.address);
                let mut live = state.clone();
                drag(&mut live, &seam.address, by);
                let rails = tree_rails(&live, AREA, DIVIDER);
                assert_eq!(rails.len(), 1, "{name}: one rail");
                assert_eq!(live.restore(rails[0].rail.slots[0]), Ok(true), "{name}");
                assert!(live.railed().is_empty(), "{name}: open");
                let (was, now) = (shares_of(&state), shares_of(&live));
                assert!(
                    was.iter().zip(&now).all(|(a, b)| (a - b).abs() < 1e-5),
                    "{name}: the pre-fold shares, {was:?} -> {now:?}"
                );
            }
        }
    }
}

/// One chart folded inside the stack or the grid beside the flow pane, or
/// one of the two charts there, is no context fold: the readback says the
/// context is folded only while every chart on one side of the flow pane is
/// on a rail.
#[test]
fn one_chart_folded_beside_the_flow_is_no_context_fold() {
    for (id, path) in [
        ("stack3+flow", vec![0]),
        ("grid4+flow", vec![0, 0]),
        ("time+time+flow", vec![]),
    ] {
        let mut state = canvas(id);
        let seam = SeamAddress { path, index: 0 };
        drag(&mut state, &seam, -AREA.w);
        assert_eq!(state.railed().len(), 1, "{id}: one chart folded");
        assert_eq!(state.flow_side_folds(), (false, false), "{id}");
        assert!(state.fold_flow_side(false, true), "{id}: the whole side");
        assert_eq!(state.flow_side_folds(), (true, false), "{id}");
    }
}

/// A drag fold marks the layout changed as a menu minimize does, even where
/// the shares come out as they were; a minimize asked of a chart already on
/// a rail changes nothing and refuses nothing.
#[test]
fn a_drag_fold_reads_as_a_layout_change_and_a_railed_chart_does_not_minimize() {
    let saved = canvas("charts-2");
    let mut live = saved.clone();
    drag(&mut live, &root(0), AREA.w);
    assert_eq!(
        shares_of(&live),
        shares_of(&saved),
        "the pair's shares kept"
    );
    assert!(!same_layout(&saved, &live), "but the layout reads changed");
    live.restore(1).unwrap();
    assert!(same_layout(&saved, &live));

    let mut grid = canvas("grid4+flow");
    drag(&mut grid, &root(0), AREA.w);
    assert_eq!(grid.railed().len(), 1, "the flow folded");
    assert_eq!(grid.minimize(4), Ok(false), "on a rail already");
    let mut grid = canvas("grid4+flow");
    drag(&mut grid, &root(0), -AREA.w);
    assert_eq!(grid.railed().len(), 4, "the whole grid folded");
    assert_eq!(grid.minimize(0), Ok(false), "no refusal: nothing to do");
    let mut cell = canvas("grid4+flow");
    let seam = SeamAddress {
        path: vec![0, 0],
        index: 0,
    };
    drag(&mut cell, &seam, -AREA.w);
    let before = cell.clone();
    assert_eq!(cell.minimize(0), Ok(false), "one cell on its rail");
    assert_eq!(cell, before, "nothing changed");
}
