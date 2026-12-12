use quantick_chart::state::BarSpec;
use quantick_chart_interaction::drawing_model::ChartPoint;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::gesture::{SharedEdit, SharedInteraction};
use quantick_drawings::{DRAWING_TOOLS, DrawingId};
use quantick_engine::DealSample;
use quantick_engine::bar_selection::{BarUnavailable, SelectionError};
use quantick_sources::config::FeedCapabilities;
use quantick_strategy::presets::StoredPreset;
use quantick_trading::{Command, OrderId};
use rust_decimal::Decimal;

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

/// A rectangle on `pane` over bars `from..=to` around a hundred; its id.
fn rectangle(pane: &mut ChartPane, from: f32, to: f32) -> DrawingId {
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    pane.drawings
        .place(tool, ChartPoint::at_time(from, 99.0, None));
    pane.drawings
        .place(tool, ChartPoint::at_time(to, 101.0, None));
    pane.drawings.items().last().expect("placed").id
}

/// `bars` closed bars of fifty flat prints each on a `Tick(50)` pane.
fn close_bars(pane: &mut ChartPane, bars: u64) {
    for id in 1..=bars * 50 {
        pane.ingest_live_trade(&quantick_engine::Trade {
            agg_id: id,
            timestamp_ms: 1_700_000_000_000 + id as i64 * 100,
            price: rust_decimal::Decimal::from(100),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
    }
}

/// Arming a region whose drawn span already ended is refused with the
/// fix in hand — "armed" over a structurally dead region is the silent
/// halt the named disarms exist to prevent.
#[test]
fn arming_a_region_that_already_ended_is_refused() {
    let (mut flow, mut charts) = stack_of(0);
    // Sixteen closed Tick(50) bars, so "the newest bar" is slot 15.
    close_bars(&mut flow, 16);
    let dead = rectangle(&mut flow, 0.0, 4.0);
    // The boundary the guard once let through: a right anchor exactly on
    // the newest *closed* bar still cannot cover the next bar to close.
    let edge = rectangle(&mut flow, 0.0, 15.0);
    let alive = rectangle(&mut flow, 0.0, 16.0);
    let form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    let mut strategies = TabStrategies::default();
    let mut arm = |flow: &mut ChartPane, drawing, label: &str| {
        let stack = PaneStackMut {
            flow,
            context: &mut charts,
        };
        let label = label.to_owned();
        stack.arm_strategy(PaneSide::Flow, &mut strategies, drawing, &form, label)
    };
    for (row, drawing) in [
        ("ended before the next bar", dead),
        ("ends on the newest closed bar", edge),
    ] {
        let refused = arm(&mut flow, drawing, row).expect_err(row);
        assert!(
            refused.to_string().contains("extend right"),
            "{row}: the refusal hands over the fix: {refused}"
        );
    }
    arm(&mut flow, alive, "ok").expect("a span covering the next slot arms");

    let index = flow.drawings.index_of(dead).expect("drawing lives");
    flow.drawings.items_mut()[index]
        .payload
        .as_any_mut()
        .downcast_mut::<quantick_drawings::RectanglePayload>()
        .expect("a rectangle carries a rectangle payload")
        .extend_right = true;
    arm(&mut flow, dead, "live").expect("extend right keeps the region alive, so arming is honest");
}

/// An arm on a context chart lands on that chart's strategies, keyed by
/// its pane id, never on the flow pane's.
#[test]
fn an_arm_on_a_context_pane_keys_the_instance_by_that_panes_id() {
    let (mut flow, mut charts) = stack_of(2);
    let drawing = rectangle(&mut charts[1], 0.0, 10.0);
    let form = StoredPreset::starting_point(quantick_engine::Side::Sell);
    let mut strategies = TabStrategies::default();
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    stack
        .arm_strategy(
            PaneSide::Time(1),
            &mut strategies,
            drawing,
            &form,
            "ctx".to_owned(),
        )
        .expect("a live region arms");
    let armed =
        |id| (strategies.anchors(id)).is_some_and(|pane| pane.for_drawing(drawing).is_some());
    assert!(armed(201), "the instance rides the chart it was armed on");
    assert!(!armed(FLOW) && !armed(200), "and no other pane");
}

/// A feed with traded volume and a deal counter.
pub(crate) fn counting() -> FeedCapabilities {
    FeedCapabilities {
        traded_volume: true,
        deal_counter: true,
        ..FeedCapabilities::none()
    }
}

#[test]
fn a_spec_already_cut_is_unchanged() {
    let (mut flow, mut charts) = stack_of(0);
    let stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    assert_eq!(
        stack.select_bar_spec(0, BarSpec::Tick(50).into(), counting()),
        Ok(None)
    );
}

/// `trades` asks for readings the pane holds, not only a feed that counts.
#[test]
fn deal_count_input_follows_the_panes_readings() {
    let (mut flow, mut charts) = stack_of(0);
    let trades = BarSpec::Trades(20).into();
    let refused = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .select_bar_spec(0, trades, counting());
    assert_eq!(
        refused,
        Err(SelectionError::Unavailable(BarUnavailable::DealCount))
    );
    flow.series.state.observe_deals(reading(1_000, 100));
    let selected = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .select_bar_spec(0, trades, counting());
    assert_eq!(selected, Ok(Some(trades)));
}

#[test]
fn a_missing_pane_selects_nothing() {
    let (mut flow, mut charts) = stack_of(1);
    let selected = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .select_bar_spec(2, BarSpec::Tick(9).into(), counting());
    assert_eq!(selected, Ok(None));
    let settled = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .settle_spec(2);
    assert_eq!(settled, None);
}

/// The selector defers a frame, then names the rule to rebuild on once.
#[test]
fn a_settled_selector_names_the_rebuild() {
    let (mut flow, mut charts) = stack_of(1);
    charts[0].spec.set(BarSpec::Time(2 * MINUTE_MS));
    let mut settle = |index| {
        PaneStackMut {
            flow: &mut flow,
            context: &mut charts,
        }
        .settle_spec(index)
    };
    assert_eq!(settle(0), None, "the flow pane cuts what it selects");
    assert_eq!(settle(1), None, "pending: this frame paints the overlay");
    assert_eq!(settle(1), Some(BarSpec::Time(2 * MINUTE_MS).into()));
}

/// A gesture that opened on another pane's mark, as the actor reports it.
fn opened_on(owner: Option<usize>) -> SharedInteraction {
    SharedInteraction {
        owner,
        edit: None,
        begin_gesture: true,
        commit_gesture: false,
    }
}

/// An edit made on a mirror lands on the store the interaction names, not on
/// "the other pane". The owner is address 2, neither the actor nor its single
/// counterpart, so arithmetic routing fails here. An unowned interaction, or
/// one naming a pane that has since gone, lands nowhere.
#[test]
fn a_shared_gesture_opens_only_on_the_pane_the_interaction_names() {
    for (row, owner, opened) in [
        ("named owner", Some(2), Some(2)),
        ("no owner", None, None),
        ("owner gone", Some(7), None),
    ] {
        let (mut flow, mut charts) = stack_of(2);
        let mut stack = PaneStackMut {
            flow: &mut flow,
            context: &mut charts,
        };
        stack.apply_shared_interactions(&[(0, opened_on(owner))]);
        for pane in 0..3 {
            let open = stack
                .read()
                .pane_at(pane)
                .expect("pane")
                .drawings
                .in_gesture();
            assert_eq!(open, opened == Some(pane), "{row}: pane {pane}");
        }
    }
}

/// A selection taken on a mirror lands on the owner and is dropped on the
/// pane that took it, so the tab never holds two; the gesture closes there.
#[test]
fn a_selection_taken_on_a_mirror_moves_to_the_owner() {
    let (mut flow, mut charts) = stack_of(2);
    select_a_mark(&mut flow);
    select_a_mark(&mut charts[1]);
    charts[1].drawings.select(None);
    let mut stack = PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    };
    let select = SharedInteraction {
        edit: Some(SharedEdit::Select(0)),
        commit_gesture: true,
        ..opened_on(Some(2))
    };
    stack.apply_shared_interactions(&[(0, select)]);
    let read = stack.read();
    let selected = |pane| read.pane_at(pane).expect("pane").drawings.selected_id();
    assert!(selected(0).is_none(), "the taker drops its selection");
    assert!(selected(2).is_some(), "the owner holds it");
    assert!(!read.pane_at(2).expect("owner").drawings.in_gesture());
}

/// Every context chart captures at the flow pane's footprint row width;
/// the flow pane itself is the source and is left alone.
#[test]
fn context_charts_follow_the_flow_panes_footprint_group() {
    let (mut flow, mut charts) = stack_of(2);
    let before = flow.series.state.footprint_group();
    let group = Decimal::new(25, 1);
    PaneStackMut {
        flow: &mut flow,
        context: &mut charts,
    }
    .follow_footprint_group(group);
    for chart in &charts {
        assert_eq!(chart.series.state.footprint_group(), group, "{}", chart.id);
    }
    assert_eq!(flow.series.state.footprint_group(), before);
}
