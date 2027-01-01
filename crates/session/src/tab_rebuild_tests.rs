//! A bar-spec change settles over two frames and re-cuts the series, keeping
//! the marks and the trader's place on the market clock.

use super::test_support::{Silent, TestPane, TestTab, tab, tab_with_history, trade};
use crate::pane_core::PaneHand;
use crate::pane_stack::TabPane as _;
use quantick_chart::history_publication::HISTORY_WORKER_TRADES;
use quantick_chart::loading::LoadingTask;
use quantick_drawings::{ChartPoint, DrawingTool};
use quantick_engine::Trade;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::bar_registry::definitions::{IMBALANCE, TICK, TRADES};
use quantick_sources::feed_event::FeedEvent;
use rust_decimal::Decimal;

#[test]
fn bar_spec_change_defers_one_frame_and_shows_the_rebuild() {
    let mut tab = tab();
    tab.flow_pane.spec.retain(TICK.of(100));
    tab.flow_pane.drawings.place(
        DrawingTool::by_id("horizontal-line").expect("registered tool"),
        ChartPoint::at_time(1.0, 100.0, None),
    );

    tab.apply_spec_changes();
    assert!(tab.loading.is_active(LoadingTask::BarRebuild));
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &TICK.of(50),
        "the arming frame must paint the overlay before the rebuild runs"
    );

    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(100));
    assert_eq!(
        tab.flow_pane.drawings.items().len(),
        1,
        "a new bar partition re-anchors the marks, it does not drop them"
    );
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

#[test]
fn a_deal_count_change_recuts_the_bars() {
    use quantick_engine::{DealSample, Side, Trade};

    let mut tab = tab();
    tab.flow_pane.spec.set(TRADES.of(20));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.spec(), &TRADES.of(20));

    // A reading every four prints of one contract, forty deals apart: a
    // rate of ten deals per contract from the second reading on.
    let mut readings = [(999, 100_u64), (1_399, 140), (1_799, 180), (2_199, 220)]
        .into_iter()
        .peekable();
    for i in 0..11_u64 {
        let at = 1_000 + i as i64 * 100;
        while let Some(&(time_ms, session_deals)) = readings.peek() {
            if time_ms > at {
                break;
            }
            tab.observe_deal_counter(DealSample {
                time_ms,
                session_deals,
            });
            readings.next();
        }
        tab.flow_pane.series.state.ingest_live(&Trade {
            agg_id: i + 1,
            timestamp_ms: at,
            price: rust_decimal::Decimal::from(100),
            quantity: rust_decimal::Decimal::ONE,
            side: Side::Buy,
        });
    }
    assert_eq!(
        tab.flow_pane.series.state.bars().len(),
        3,
        "every 20 deals: 160, 180 and 200"
    );

    // The trader types a new count: the selector settles, the bars re-cut.
    tab.flow_pane.spec.retain(TRADES.of(40));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.spec(), &TRADES.of(40));
    assert_eq!(
        tab.flow_pane.series.state.bars().len(),
        2,
        "every 40 deals: 160 and 200"
    );
}

/// Another timeframe is fitted anew, whatever scale the old bars were read
/// on; bars rebuilt on the same rule keep his.
#[test]
fn only_a_new_bar_spec_fits_the_price_again() {
    let mut tab = tab_with_history(200);
    assert!(
        tab.flow_pane
            .price_view_mut(quantick_orderflow::LaneSide::Trail)
            .set_manual_range(10.0, 20.0)
    );
    let reason = quantick_strategy::DisarmReason::TimelineReset;
    tab.recut_pane_with(0, reason, |pane| pane.rebuild_bars());
    assert_eq!(
        tab.flow_pane
            .price_view_of(quantick_orderflow::LaneSide::Trail)
            .manual_range(),
        Some((10.0, 20.0))
    );

    tab.flow_pane.model.candles_px = 1_000.0;
    assert!(!tab.flow_pane.live_frame(false, 600.0).room);
    assert!(tab.set_pane_bar_spec(0, TICK.of(50)).unwrap());
    assert!(
        tab.flow_pane
            .price_view_of(quantick_orderflow::LaneSide::Trail)
            .is_auto()
    );
    assert!(
        tab.flow_pane.live_frame(false, 600.0).room,
        "four bars leave room for history"
    );
}

/// On a rule so long that its one bar is still forming, history that comes is
/// fitted with a menu open, once his hand is off the pane.
#[test]
fn a_new_bar_spec_fits_the_history_that_comes_later() {
    let mut tab = tab_with_history(200);
    let mut older = tab.flow_pane.series_read().closed_bars();
    for bar in &mut older {
        bar.open_time -= 1_000_000;
    }
    assert!(tab.set_pane_bar_spec(0, TICK.of(500)).unwrap());
    let pane = &mut tab.flow_pane;
    let newest = older.last().cloned();
    let (few, wide) = ((99.0, 101.0), (0.0, 900.0));
    let menu = |held| PaneHand {
        held,
        busy: true,
        now: 1.0,
    };
    pane.take_hand(menu(false));
    let frame = pane.live_frame(false, 600.0);
    pane.price_view_mut(quantick_orderflow::LaneSide::Trail)
        .follow(newest.as_ref(), few, frame);
    assert!(pane.install_history_prefix(older));
    for (held, fitted) in [(true, few), (false, wide)] {
        pane.take_hand(menu(held));
        let frame = pane.live_frame(false, 600.0);
        let view = pane.price_view_mut(quantick_orderflow::LaneSide::Trail);
        view.follow(newest.as_ref(), wide, frame);
        assert_eq!(view.resolve(few), fitted, "held: {held}");
    }
}

#[test]
fn a_still_moving_selector_keeps_deferring_the_rebuild() {
    let mut tab = tab();
    tab.flow_pane.spec.retain(TICK.of(100));
    tab.apply_spec_changes();
    tab.flow_pane.spec.retain(TICK.of(200)); // the drag continues
    tab.apply_spec_changes();
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &TICK.of(50),
        "no rebuild mid-gesture"
    );
    assert!(tab.loading.is_active(LoadingTask::BarRebuild));

    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(200));
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

#[test]
fn an_unchanged_spec_never_arms_the_rebuild_indicator() {
    let mut tab = tab();
    tab.apply_spec_changes();
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
    assert!(tab.flow_pane.spec.pending().is_none());
}

/// The unit chips write one field and nothing else: a unit-only change
/// is a whole spec change, and the same two settle frames every selector
/// gets must re-cut the series.
#[test]
fn switching_only_the_imbalance_unit_recuts_the_series() {
    let mut tab = tab();
    tab.flow_pane
        .spec
        .update(
            quantick_engine::bar_selection::SelectionCommand::Select(IMBALANCE.id),
            quantick_engine::bar_selection::BarInputAvailability::ALL,
        )
        .unwrap();
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &IMBALANCE.of(100),
        "the kind switch lands on the default trades unit first"
    );

    tab.flow_pane
        .spec
        .update(
            quantick_engine::bar_selection::SelectionCommand::Choice {
                name: "imbalance_unit",
                value: "volume",
            },
            quantick_engine::bar_selection::BarInputAvailability::ALL,
        )
        .unwrap();
    tab.apply_spec_changes();
    assert!(
        tab.loading.is_active(LoadingTask::BarRebuild),
        "the arming frame shows the rebuild overlay"
    );
    tab.apply_spec_changes();
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &IMBALANCE
            .of(100)
            .with_choice("imbalance_unit", "volume")
            .unwrap(),
        "a unit-only change rebuilds the series"
    );
}

/// A view following the live edge is already anchored to the newest bar,
/// whatever the rebuild does to the ones behind it.
#[test]
fn a_rebuild_leaves_a_live_view_at_the_live_edge() {
    let mut tab = tab_with_history(400);
    assert!(tab.flow_pane.model.viewport.follows_live());
    tab.flow_pane.spec.retain(TICK.of(40));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert!(tab.flow_pane.model.viewport.follows_live());
    assert_eq!(
        tab.flow_pane
            .model
            .viewport
            .right_edge_bar(tab.flow_pane.slots()),
        9.0
    );
}

/// Finer, not coarser: the series grows and the same market time moves to
/// a much higher index. Following that is what keeps the user's place.
#[test]
fn a_finer_spec_follows_the_same_market_time_forward() {
    let mut tab = tab_with_history(400);
    tab.flow_pane.spec.retain(TICK.of(40));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    let slots = tab.flow_pane.slots();
    let spacing = tab.flow_pane.model.viewport.px_per_bar();
    tab.flow_pane
        .model
        .viewport
        .pan_pixels(5.0 * spacing, slots); // back to bar 4 of 10
    let was_showing = tab
        .flow_pane
        .right_edge_time()
        .expect("a bar under the edge");

    tab.flow_pane.spec.retain(TICK.of(1));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.bars().len(), 400);
    let edge = tab
        .flow_pane
        .model
        .viewport
        .right_edge_bar(tab.flow_pane.slots());
    assert_eq!(
        edge, 160.0,
        "bar 4 of tick(40) opens on trade 161 — bar 160 of tick(1)"
    );
    assert_eq!(tab.flow_pane.right_edge_time(), Some(was_showing));
}

/// The dark chart: with the view panned into history, a coarser spec cuts
/// the same trades into far fewer bars, and the old right-edge index falls
/// off the end of the series — leaving the window over empty space, where
/// nothing is drawn at all.
#[test]
fn a_rebuild_keeps_the_view_on_the_market_time_it_was_showing() {
    let mut tab = tab_with_history(400);
    // Pan back to bar 200 of 400 and remember what the edge was showing.
    let slots = tab.flow_pane.slots();
    let spacing = tab.flow_pane.model.viewport.px_per_bar();
    tab.flow_pane
        .model
        .viewport
        .pan_pixels(200.0 * spacing, slots);
    assert!(!tab.flow_pane.model.viewport.follows_live());
    let was_showing = tab
        .flow_pane
        .right_edge_time()
        .expect("a bar under the edge");

    // Coarsen: 400 trades become 10 bars, so index 200 no longer exists.
    tab.flow_pane.spec.retain(TICK.of(40));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    assert_eq!(tab.flow_pane.series.state.bars().len(), 10);

    let slots = tab.flow_pane.slots();
    let (start, end) = tab.flow_pane.model.viewport.visible_range(800.0, slots);
    assert!(
        start < end,
        "the window must still hold bars, got {start}..{end} of {slots}"
    );
    let now_showing = tab.flow_pane.right_edge_time().expect("still on a bar");
    let bar = &tab.flow_pane.series.state.bars()
        [tab.flow_pane.model.viewport.right_edge_bar(slots) as usize];
    assert!(
        bar.open_time <= was_showing && was_showing <= bar.close_time,
        "the edge bar ({}..{}) must span the time it was showing ({was_showing})",
        bar.open_time,
        bar.close_time
    );
    assert!(now_showing <= was_showing, "never jumps into the future");
}

#[test]
fn subfloor_shared_bar_operation_applies_only_the_effective_configuration() {
    let mut tab = tab_with_history(50);
    for id in ["volume", "dollar"] {
        let raw = BUILTIN_BARS.parse(&format!("{id}:0.000000001")).unwrap();
        let effective = raw.clamped();
        assert!(tab.set_pane_bar_spec(0, raw).unwrap());
        assert_eq!(tab.flow_pane.series.state.spec(), &effective);
        assert_eq!(tab.flow_pane.spec.spec(), effective);
        let revision = tab.flow_pane.series.state.series_revision();
        tab.apply_spec_changes();
        tab.apply_spec_changes();
        assert_eq!(tab.flow_pane.spec.pending(), None);
        assert_eq!(
            tab.flow_pane.series.state.series_revision(),
            revision,
            "no deferred second rebuild"
        );
        assert!(!tab.set_pane_bar_spec(0, raw).unwrap());
        assert_eq!(
            tab.flow_pane.series.state.series_revision(),
            revision,
            "repeated request is a no-op"
        );
    }
}

#[test]
fn switching_to_a_single_pane_before_the_context_pane_is_built_ends_the_rebuild() {
    use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};

    let mut tab = tab();
    tab.set_layout(CanvasLayout::TimeAndFlow);
    assert!(tab.loading.is_active(LoadingTask::BarRebuild));
    tab.set_layout(CanvasLayout::Single);

    let style = quantick_chart::style::ChartStyle::default();
    let config = crate::tab_core_tests::config();
    tab.apply_pending_layout(0, &config, &style, &mut PaneIdAllocator::new());
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

/// A background tab never runs `apply_spec_changes`, so nothing but the
/// layout frames may clear its indicator: a declared layout replaced by a
/// restored wider one, before either was built, must not leave it lit.
#[test]
fn a_background_tab_clears_the_rebuild_after_a_restored_layout_lands() {
    use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};

    let mut tab = tab();
    tab.set_layout(CanvasLayout::TimeAndFlow);
    tab.set_layout(CanvasLayout::TimeTimeAndFlow);
    assert!(tab.loading.is_active(LoadingTask::BarRebuild));

    let style = quantick_chart::style::ChartStyle::default();
    let config = crate::tab_core_tests::config();
    let mut ids = PaneIdAllocator::new();
    tab.apply_pending_layout(0, &config, &style, &mut ids);
    assert!(
        tab.loading.is_active(LoadingTask::BarRebuild),
        "one pane per frame: the second is still due"
    );
    tab.apply_pending_layout(0, &config, &style, &mut ids);
    assert_eq!(tab.time_panes.len(), 2);
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

/// More prints than a frame recuts in place, the cut held back at first.
fn tab_with_a_long_tape() -> TestTab {
    let mut tab = tab_with_history(HISTORY_WORKER_TRADES as u64 + 10_000);
    tab.flow_pane.hold_history_publication(true);
    tab
}

/// Frames until the flow pane shows `spec`.
fn frames_until_shown(tab: &mut TestTab, spec: quantick_chart::state::BarConfiguration) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while tab.flow_pane.series.state.spec() != &spec {
        assert!(
            std::time::Instant::now() < deadline,
            "the bars never landed"
        );
        std::thread::yield_now();
        tab.drain_feed(0);
    }
}

#[test]
fn a_long_tape_keeps_its_bars_until_the_new_ones_land() {
    let mut tab = tab_with_a_long_tape();
    let shown = tab.flow_pane.series.state.bars().len();
    tab.flow_pane.spec.retain(TICK.of(100));
    for _ in 0..50 {
        tab.apply_spec_changes();
        tab.drain_feed(0);
        assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(1));
        assert_eq!(tab.flow_pane.series.state.bars().len(), shown, "no blank");
        assert!(
            tab.loading.is_active(LoadingTask::BarRebuild),
            "and says so"
        );
    }
    tab.flow_pane.hold_history_publication(false);
    frames_until_shown(&mut tab, TICK.of(100));
    assert_eq!(tab.flow_pane.series.state.bars().len(), shown / 100);
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

/// A tab left mid-cut is only drained, so the cut must leave nothing for a
/// frame to settle.
#[test]
fn a_tab_left_mid_cut_clears_the_rebuild_when_the_bars_land() {
    // Either frame of the selector's two can be the last one drawn.
    for frames in 1..=2 {
        let mut tab = tab_with_a_long_tape();
        assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
        for _ in 0..frames {
            tab.apply_spec_changes();
        }
        tab.flow_pane.hold_history_publication(false);
        frames_until_shown(&mut tab, TICK.of(100));
        assert!(
            !tab.loading.is_active(LoadingTask::BarRebuild),
            "left after {frames} frames"
        );
    }
}

#[test]
fn a_switch_taken_back_before_it_lands_changes_nothing() {
    let mut tab = tab_with_a_long_tape();
    assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
    assert!(tab.flow_pane.recut_pending().is_some());
    tab.flow_pane.spec.retain(TICK.of(1));
    tab.apply_spec_changes();
    assert!(tab.flow_pane.recut_pending().is_none());
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(1));
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

/// The new bars land late: under a hand they wait, and afterwards the market
/// time at the right edge is what the trader left, the price fitted to them.
#[test]
fn late_bars_wait_for_the_hand_and_then_keep_the_market_time() {
    use quantick_orderflow::LaneSide;
    let mut tab = tab_with_a_long_tape();
    tab.time_panes.push(TestPane::time(100, 60_000));
    let slots = tab.flow_pane.slots();
    let view = &mut tab.flow_pane.model.viewport;
    view.pan_pixels(20_000.0 * view.px_per_bar(), slots);
    let zoom = Some((90.0, 110.0));
    tab.flow_pane
        .price_view_mut(LaneSide::Trail)
        .set_manual_range(90.0, 110.0);
    let (edge, width) = (
        tab.flow_pane.right_edge_time(),
        tab.flow_pane.model.viewport.px_per_bar(),
    );
    assert!(edge.is_some(), "the view is in the past");

    tab.flow_pane.hold_history_publication(false);
    assert!(tab.set_pane_bar_spec(0, TICK.of(10)).unwrap());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !tab.flow_pane.prepare_history() {
        assert!(
            std::time::Instant::now() < deadline,
            "the bars never landed"
        );
        std::thread::yield_now();
    }
    let mut moved = edge;
    for _ in 0..10 {
        // An order just aimed, whichever pane it is on: one hand. The view
        // still drags under it.
        tab.time_panes[0].keep_hand(true);
        let slots = tab.flow_pane.slots();
        (tab.flow_pane.model.viewport).pan_pixels(width * 20.0, slots);
        moved = tab.flow_pane.right_edge_time();
        tab.drain_feed(0);
        assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(1));
        assert_eq!(tab.flow_pane.right_edge_time(), moved);
        let held = tab.flow_pane.price_view_of(LaneSide::Trail).manual_range();
        assert_eq!(held, zoom, "nor the price, under his hand");
    }
    tab.drain_feed(0);
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(10));
    assert!(moved < edge, "the drag went further back");
    let (was, now) = (moved.unwrap(), tab.flow_pane.right_edge_time().unwrap());
    let late = tab.flow_pane.series.state.bars().iter();
    let bar = late.rev().find(|bar| bar.open_time <= was).unwrap();
    assert_eq!(now, bar.open_time, "the new bar holding the old edge");
    assert_eq!(tab.flow_pane.model.viewport.px_per_bar(), width);
    let shown = tab.flow_pane.price_view_of(LaneSide::Trail).manual_range();
    assert_eq!(
        shown, None,
        "the new bars are fitted, as a short tape's are"
    );
}

/// A buy strategy armed over 90 to 110, from the first bar to far ahead.
fn arm_buyer(tab: &mut TestTab) {
    use quantick_strategy::presets::StoredPreset;
    let rectangle = DrawingTool::by_id("rectangle").expect("registered tool");
    let drawings = &mut tab.flow_pane.drawings;
    drawings.place(rectangle, ChartPoint::at_time(0.0, 90.0, None));
    let ahead = HISTORY_WORKER_TRADES as f32 + 20_000.0;
    drawings.place(rectangle, ChartPoint::at_time(ahead, 110.0, None));
    let drawing = drawings.items()[0].id;
    let mut form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    let side = quantick_chart_interaction::pane::PaneSide::Flow;
    tab.arm_strategy_instance(&mut Silent, side, drawing, &form, "test".to_owned())
        .expect("the form compiles and the drawing exists");
}

fn armed(tab: &TestTab) -> bool {
    let anchors = tab.core.market.strategies.anchors(tab.flow_pane.id);
    anchors.expect("anchored").instances[0].watching()
}

/// The click disarms: a strategy never trades the old bars while the new are cut.
#[test]
fn strategies_disarm_when_the_switch_is_asked_for() {
    let mut tab = tab_with_a_long_tape();
    arm_buyer(&mut tab);
    assert!(armed(&tab));
    assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(1));
    assert!(!armed(&tab), "at the click, not when the bars land");
}

/// Nor does one armed while the new bars are cut.
#[test]
fn a_strategy_armed_during_the_cut_never_trades_the_old_bars() {
    for switching in [false, true] {
        let mut tab = tab();
        let print = |id: u64, price: &str| Trade {
            price: Decimal::from_str_exact(price).unwrap(),
            ..trade(id)
        };
        let long = HISTORY_WORKER_TRADES as u64 + 10_000;
        assert!(tab.set_pane_bar_spec(0, TICK.of(2)).unwrap());
        let tape = (1..=long).map(|id| print(id, "100")).collect();
        tab.port.events.push_back(FeedEvent::Backfilled(tape));
        tab.drain_feed(0);
        tab.flow_pane.hold_history_publication(true);
        if switching {
            assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
        }
        arm_buyer(&mut tab);
        assert!(armed(&tab));
        // Three small bars, then one that breaks out.
        let prices = ["100", "101", "101", "102", "102", "103", "103", "107"];
        for (id, price) in (long + 1..).zip(prices) {
            tab.port.events.push_back(FeedEvent::Live(print(id, price)));
            tab.drain_feed(0);
        }
        assert_eq!(tab.flow_pane.recut_pending().is_some(), switching);
        assert_eq!(tab.paper.is_flat(), switching, "switching: {switching}");
        // The control: without a switch the same prints fire it.
        assert!(!switching || !armed(&tab));
    }
}

/// The worker gives up after two failures; the switch the trader asked for
/// still happens, in the frame as a short tape's does.
#[test]
fn a_switch_the_worker_gave_up_is_cut_in_the_frame() {
    let mut tab = tab_with_a_long_tape();
    assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
    tab.flow_pane.fail_history_publication();
    tab.drain_feed(0);
    assert_eq!(tab.flow_pane.series.state.spec(), &TICK.of(100));
    assert!(tab.flow_pane.recut_pending().is_none());
    assert!(!tab.loading.is_active(LoadingTask::BarRebuild));
}

/// Shown bars lag the choice; what is saved must not.
#[test]
fn the_rule_being_cut_is_the_one_a_record_keeps() {
    let mut tab = tab_with_a_long_tape();
    assert!(tab.set_pane_bar_spec(0, TICK.of(100)).unwrap());
    let chosen = TICK.of(100).to_config_string();
    assert_eq!(tab.flow_pane.chosen_spec().to_config_string(), chosen);
    assert_ne!(tab.flow_pane.series.bar_config(), chosen);
}

/// A replay's control trace hands every switch recorded up to the playhead to
/// one frame, so a seek can ask for hundreds: together they cost one cut.
#[test]
fn many_switches_in_one_frame_cut_a_long_tape_once() {
    let mut tab = tab_with_a_long_tape();
    let before = tab.flow_pane.pagination_revision();
    // Every third ask is for the rule already shown, taking the switch back.
    for spec in [1_000, 1, 7].into_iter().cycle().take(100) {
        tab.set_pane_bar_spec(0, TICK.of(spec)).unwrap();
    }
    assert_eq!(
        tab.flow_pane.pagination_revision(),
        before,
        "no ask may cut the tape in its frame"
    );
    tab.flow_pane.hold_history_publication(false);
    frames_until_shown(&mut tab, TICK.of(1_000));
    assert_eq!(
        tab.flow_pane.pagination_revision(),
        before + 1,
        "only the last rule asked for is cut"
    );
}
