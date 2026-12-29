//! A bar-spec change settles over two frames and re-cuts the series, keeping
//! the marks and the trader's place on the market clock.

use super::test_support::{tab, tab_with_history};
use crate::pane_core::PaneHand;
use quantick_chart::loading::LoadingTask;
use quantick_drawings::{ChartPoint, DrawingTool};
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::bar_registry::definitions::{IMBALANCE, TICK, TRADES};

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
