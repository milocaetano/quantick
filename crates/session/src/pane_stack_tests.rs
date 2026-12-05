use quantick_chart::state::BarSpec;
use quantick_chart_interaction::drawing_model::ChartPoint;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{DRAWING_TOOLS, DrawingId};
use quantick_engine::DealSample;
use quantick_trading::{Command, OrderId};

use super::{PaneStack, PaneStackMut};
use crate::pane_core::tests::ChartPane;
use crate::strategies::TabStrategies;
use crate::strategies_tests::resting;

const FLOW: u64 = 1;
const MINUTE_MS: i64 = 60_000;

/// A flow pane and `context` charts behind it, ids `200..`.
fn stack_of(context: usize) -> (ChartPane, Vec<ChartPane>) {
    let charts = (0..context).map(|slot| ChartPane::time(200 + slot as u64, MINUTE_MS));
    (
        ChartPane::flow(FLOW, BarSpec::Tick(50), String::new()),
        charts.collect(),
    )
}

fn ids(context: &[ChartPane]) -> Vec<u64> {
    context.iter().map(|pane| pane.id).collect()
}

/// A horizontal line placed on `pane`, left selected; its id.
fn select_a_mark(pane: &mut ChartPane) -> DrawingId {
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line");
    let point = ChartPoint::at_time(0.5, 100.0, None);
    pane.drawings
        .place(tool.expect("the horizontal line is registered"), point);
    pane.drawings
        .selected_id()
        .expect("placement selects what it completed")
}

/// The order the stack draws in is the order it holds, so moving a chart
/// moves the pane rather than swapping what is inside two of them: the
/// drawings, indicators and bars travel with the chart the trader moved.
#[test]
fn moving_a_chart_carries_the_pane_and_closes_up_behind_it() {
    for (row, context, from, to, slots, after) in [
        ("bottom to top", 3, 3, 1, (2, 0), vec![202, 200, 201]),
        ("one slot swaps neighbours", 2, 1, 2, (0, 1), vec![201, 200]),
    ] {
        let (mut flow, mut charts) = stack_of(context);
        let stack = PaneStackMut {
            flow: &mut flow,
            context: &mut charts,
        };
        assert_eq!(stack.move_context_pane(from, to), Some(slots), "{row}");
        assert_eq!(
            ids(&charts),
            after,
            "{row}: the pane moved, the rest kept order"
        );
    }
}

/// Refused rather than clamped: address `0` is the flow pane, which does not
/// move; an address past the end names a chart that is not there; a move
/// onto itself must read as "nothing happened" to a caller that retried.
#[test]
fn a_move_the_stack_cannot_make_is_refused_and_changes_nothing() {
    for (row, context, from, to) in [
        ("the flow pane does not move", 2, 0, 1),
        ("nor is it a destination", 2, 1, 0),
        ("destination past the end", 2, 1, 9),
        ("source past the end", 2, 9, 1),
        ("both past the end", 2, 7, 8),
        ("onto itself", 2, 2, 2),
        ("a lone chart onto itself", 1, 1, 1),
        ("a lone chart has nowhere to go", 1, 1, 2),
    ] {
        let (mut flow, mut charts) = stack_of(context);
        let before = ids(&charts);
        let stack = PaneStackMut {
            flow: &mut flow,
            context: &mut charts,
        };
        assert_eq!(stack.move_context_pane(from, to), None, "{row}");
        assert_eq!(
            ids(&charts),
            before,
            "{row}: the stack is exactly as it was"
        );
    }
}

#[test]
fn a_missing_context_slot_falls_back_to_the_flow_pane() {
    let (mut flow, mut charts) = stack_of(1);
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    assert_eq!(stack.pane(PaneSide::Time(0)).id, 200);
    assert_eq!(stack.pane(PaneSide::Time(5)).id, FLOW, "read");
    assert_eq!(
        stack.pane_at(5).map(|pane| pane.id),
        None,
        "an index is never a fallback"
    );
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert_eq!(stack.pane_mut(PaneSide::Time(5)).id, FLOW, "written");
}

#[test]
fn aiming_at_a_pane_clears_every_other_selection_and_names_its_side() {
    let (mut flow, mut charts) = stack_of(2);
    select_a_mark(&mut flow);
    for chart in &mut charts {
        select_a_mark(chart);
    }
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert_eq!(stack.aim_drawing_at(999), None, "no pane has that id");
    assert!(
        flow.drawings.selected().is_some(),
        "an unknown id clears nothing"
    );

    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert_eq!(stack.aim_drawing_at(201), Some(PaneSide::Time(1)));
    assert!(flow.drawings.selected().is_none());
    assert!(charts[0].drawings.selected().is_none());
    assert!(
        charts[1].drawings.selected().is_some(),
        "the aimed pane keeps its own"
    );
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    assert_eq!(stack.drawing_side(PaneSide::Flow), PaneSide::Time(1));
}

#[test]
fn content_editing_leaves_exactly_one_pane_holding_the_index() {
    let (mut flow, mut charts) = stack_of(2);
    for target in [PaneSide::Time(1), PaneSide::Flow, PaneSide::Time(0)] {
        let stack = PaneStackMut {
            flow: &mut flow,
            context: &mut charts,
        };
        stack.set_content_editing(Some((target, 4)));
        let stack = PaneStack {
            flow: &flow,
            context: &charts,
        };
        let holding: Vec<_> = (stack.panes())
            .filter_map(|(pane, side)| pane.gestures.content_editing.map(|index| (side, index)))
            .collect();
        assert_eq!(holding, vec![(target, 4)], "{target:?}");
    }
    PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .set_content_editing(None);
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    assert!(
        stack
            .panes()
            .all(|(pane, _)| pane.gestures.content_editing.is_none())
    );
}

/// The sweep drops the instance whose drawing no pane holds and the take
/// drains every pane of the stack, in stack order — and no pane outside it.
#[test]
fn strategy_cleanup_sweeps_orphans_and_takes_every_pane_of_the_stack() {
    let (mut flow, charts) = stack_of(1);
    let kept = select_a_mark(&mut flow);
    let mut strategies = TabStrategies::default();
    strategies.pane_mut(FLOW).anchors.arm(resting(kept));
    strategies.pane_mut(FLOW).disarm(kept);
    strategies
        .pane_mut(200)
        .anchors
        .arm(resting(DrawingId(999)));
    strategies.pane_mut(9).anchors.arm(resting(DrawingId(5)));
    strategies.pane_mut(9).disarm(DrawingId(5));

    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    let cancel = Command::CancelOrder { id: OrderId(11) };
    assert_eq!(
        stack.strategy_cleanup(&mut strategies),
        vec![cancel, cancel],
        "the flow pane's disarm, then the context chart's orphan"
    );
    assert!(
        strategies.anchors(200).expect("the pane").is_empty(),
        "swept"
    );
    assert!(
        !strategies.take_cleanup(&[9]).is_empty(),
        "a pane outside the stack keeps its own"
    );
    assert!(
        stack.strategy_cleanup(&mut strategies).is_empty(),
        "drained once"
    );
}

fn reading(time_ms: i64, session_deals: u64) -> DealSample {
    DealSample {
        time_ms,
        session_deals,
    }
}

/// Every pane retains the batch; only a pane whose *applied* rule cuts by
/// deals is named for a recut — a selector moved a frame ahead is not.
#[test]
fn retained_readings_reach_every_pane_and_name_the_panes_cutting_by_deals() {
    let (mut flow, mut charts) = stack_of(2);
    charts[0].series.state.set_spec(BarSpec::Trades(20));
    charts[1].spec.set(BarSpec::Trades(20));
    let batch = [reading(1_000, 100), reading(2_000, 140)];
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert_eq!(stack.retain_deals(&batch).as_slice(), &[1]);
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    for (pane, side) in stack.panes() {
        assert_eq!(pane.series.state.deal_samples(), &batch, "{side:?}");
    }
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert!(
        stack.retain_deals(&[]).is_empty(),
        "nothing retained, nothing to recut"
    );
}

#[test]
fn one_reading_reaches_every_pane() {
    let (mut flow, mut charts) = stack_of(1);
    PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .observe_deals(reading(1_000, 100));
    assert_eq!(flow.series.state.deal_samples(), &[reading(1_000, 100)]);
    assert_eq!(
        charts[0].series.state.deal_samples(),
        &[reading(1_000, 100)]
    );
}

/// The pane's retained `trades` rule, or the registry's default where the
/// address names no pane.
#[test]
fn the_trades_rule_is_the_panes_retained_one_else_the_default() {
    let (mut flow, charts) = stack_of(1);
    flow.spec.set(BarSpec::Trades(7));
    flow.spec.set(BarSpec::Tick(50));
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    assert_eq!(stack.trades_spec(0), BarSpec::Trades(7));
    let default = quantick_engine::bar_registry::BUILTIN_BARS
        .find("trades")
        .expect("registered trades")
        .default_config();
    assert_ne!(default, BarSpec::Trades(7), "the rows differ");
    assert_eq!(stack.trades_spec(9), default);
}

/// Flow first, then the context column in its order; the first visible
/// slot is the host's answer for each pane.
#[test]
fn the_session_views_list_the_flow_pane_first() {
    let (flow, charts) = stack_of(2);
    let stack = PaneStack {
        flow: &flow,
        context: &charts,
    };
    let views = stack.views(|pane| (pane.id != FLOW).then_some(pane.id as usize));
    let read: Vec<_> = (views.iter())
        .map(|view| (view.interval_ms, view.first_visible_slot))
        .collect();
    assert_eq!(
        read,
        vec![
            (None, None),
            (Some(MINUTE_MS), Some(200)),
            (Some(MINUTE_MS), Some(201))
        ]
    );
}
