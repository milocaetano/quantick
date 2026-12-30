//! What a tab owes its panes: routing, ordering, collapsing and aiming.
//!
//! The four suites that were inline in `tab.rs`, kept under their own names.

use super::test_support::{TestPane, TestTab, tab};
use super::*;
use crate::session_tests::{MINUTE, candle, trade};
use quantick_chart::geometry::PixelRect;
use quantick_engine::DEFAULT_TIME_INTERVAL_MS;
use quantick_engine::bar_registry::definitions::{TICK, TIME};
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::config::DeclaredLayout;
use quantick_workspace::canvas::CanvasRect;
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};

/// A tab with `context` context panes stacked beside its flow pane.
fn tab_with_context_panes(context: usize) -> TestTab {
    let mut tab = tab();
    for slot in 0..context {
        tab.time_panes
            .push(TestPane::time(100 + slot as u64, DEFAULT_TIME_INTERVAL_MS));
    }
    tab
}

/// The two-feed config with the test tab's own `binance` feed declaring
/// `layout` and `bars`.
fn declaring(layout: Option<DeclaredLayout>, bars: Option<&str>) -> AppConfig {
    let mut config = crate::tab_core_tests::config();
    config.feeds.push(quantick_stores::config::FeedConfig {
        default_layout: layout,
        default_bars: bars.map(str::to_owned),
        ..quantick_stores::config::FeedConfig::new(
            "binance",
            "Binance",
            quantick_sources::config::ProviderKind::Binance,
            &["BTCUSDT"],
        )
    });
    config
}

/// Build what the last layout switch left pending, as the next frame does.
pub(super) fn build_pending(tab: &mut TestTab, config: &AppConfig) {
    let style = quantick_chart::style::ChartStyle::default();
    tab.apply_pending_layout(0, config, &style, &mut PaneIdAllocator::new());
}

#[cfg(test)]
mod shared_routing_tests {
    use super::*;

    /// Collapsing must not spend the width it collapses.
    ///
    /// `split_fraction` is the trader's own sizing and the only thing that can
    /// restore the column. A collapse that overwrote it — with a rail's width,
    /// or with a default — would hand back a different chart from the one that
    /// was put away.
    #[test]
    fn collapsing_a_column_keeps_the_width_it_springs_back_to() {
        let mut tab = tab_with_context_panes(1);
        tab.set_layout(CanvasLayout::TimeAndFlow);
        tab.canvas.split_fraction = 0.42;

        assert!(tab.canvas.fold(false, true), "a column to fold");
        assert_eq!(
            tab.canvas.split_fraction, 0.42,
            "the collapse spent the width it was supposed to remember"
        );

        // And again: a second collapse must not overwrite it either.
        tab.canvas.fold(false, true);
        assert_eq!(tab.canvas.split_fraction, 0.42);

        tab.canvas.fold(false, false);
        assert_eq!(
            tab.canvas.split_fraction, 0.42,
            "the column came back at a width the trader never chose"
        );
    }

    /// The flow pane is address `0` and the context stack follows it, whatever
    /// order they are drawn in. A reader who took this for a left-to-right
    /// order would mirror every edit, so it is pinned.
    #[test]
    fn panes_are_addressed_flow_first_then_the_context_stack() {
        let tab = tab_with_context_panes(2);
        assert_eq!(tab.pane_count(), 3);
        assert_eq!(
            tab.pane_at(0).map(|pane| pane.id),
            Some(tab.flow_pane.id),
            "address 0 is the flow pane"
        );
        assert_eq!(tab.pane_at(1).map(|pane| pane.id), Some(100));
        assert_eq!(tab.pane_at(2).map(|pane| pane.id), Some(101));
        assert!(tab.pane_at(3).is_none(), "there is no fourth pane");
    }

    #[test]
    fn flow_and_upper_context_collapsed_focus_the_visible_lower_chart() {
        let mut tab = tab_with_context_panes(2);
        tab.canvas.layout = CanvasLayout::TimeTimeAndFlow;
        tab.canvas.state =
            quantick_workspace::canvas::CanvasState::from_preset(tab.canvas.layout.preset());
        tab.canvas
            .restore_context_heights(&[0.4, 0.6], &[true, false]);
        tab.canvas.fold(true, true);
        for stale_focus in [PaneSide::Flow, PaneSide::Time(0), PaneSide::Time(9)] {
            tab.focus = stale_focus;
            assert_eq!(tab.focused_side(), PaneSide::Time(1));
            assert_eq!(tab.focused_pane().id, 101);
        }
    }
}

#[cfg(test)]
mod move_pane_tests {
    use super::*;

    /// One trade at `ms`, cheap enough to build a block from.
    fn older_trade(ms: i64) -> quantick_engine::Trade {
        quantick_engine::Trade {
            agg_id: ms as u64,
            timestamp_ms: ms,
            price: rust_decimal::Decimal::new(1000, 1),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        }
    }

    #[test]
    fn an_opening_slice_draws_without_answering_the_traders_press() {
        // The defect the trader-ux review caught, and the reason the opening
        // block has an event of its own rather than reusing the reply.
        //
        // The bridge fills the session in behind the chart in thirty-odd
        // slices. A trader who presses `+ older` while that is happening has
        // raised a loading indicator and started a campaign; if a slice
        // arrived as `HistoryPrepended` it would stop that indicator on
        // history the trader did not ask for, and hand the campaign a page it
        // did not fetch — so a run could spend its budget, or declare itself
        // finished, on tape it never pulled.
        let mut tab = tab();
        // The tab already has its own opening request in flight, so the count
        // is asserted as a delta rather than against zero: what matters is
        // that an opening slice answers nothing, whatever else is outstanding.
        tab.loading.begin(LoadingTask::History);
        let before = tab.loading.count(LoadingTask::History);
        assert!(before > 0, "the press raised an indicator to begin with");

        let slice: Vec<_> = (0..8).map(|i| older_trade(1_000 + i)).collect();
        tab.port.events.push_back(FeedEvent::OpeningPrepended {
            trades: slice.clone(),
            remaining: Some(4),
        });
        tab.drain_feed(0);

        assert_eq!(
            tab.loading.count(LoadingTask::History),
            before,
            "an opening slice must leave the trader's own loading indicator up"
        );
        assert_eq!(
            tab.core.history_trades,
            slice.len(),
            "and it is still charted and counted — it is the trader's morning"
        );
        assert_eq!(
            tab.core.session.opening_slices_remaining(),
            Some(4),
            "and how much of the session is still arriving is readable, not              only loggable: an operator has to be able to tell a chart that is              still filling from one that has all it will get"
        );
    }

    #[test]
    fn a_page_the_trader_asked_for_still_answers_the_press() {
        // The other half, so the test above cannot pass by the reply path
        // having quietly stopped working.
        let mut tab = tab();
        tab.loading.begin(LoadingTask::History);
        let before = tab.loading.count(LoadingTask::History);
        tab.port
            .events
            .push_back(FeedEvent::HistoryPrepended(vec![older_trade(1_000)]));
        tab.drain_feed(0);
        assert_eq!(
            tab.loading.count(LoadingTask::History),
            before - 1,
            "a reply settles exactly the one press that asked for it"
        );
    }
}

#[cfg(test)]
mod collapse_path_tests {
    use super::*;

    /// A workspace saved with its charts put away reopens with them put away.
    ///
    /// The order inside `restore_canvas` is the whole test: `set_layout` opens
    /// the column it reveals, which is right for a menu click and wrong for a
    /// restore. Assigned before that call, the flag was overwritten every
    /// time — and the next `capture_arrangement` wrote the wrong answer back
    /// A three-pane workspace records one bar rule per context chart, and
    /// each chart opens on its own. Before `context_bars` existed the file
    /// kept one interval and both charts opened on it — the bottom chart lost
    /// its timeframe on every restart.
    #[test]
    fn a_restored_stack_opens_each_context_chart_on_its_own_rule() {
        let mut tab = tab();
        tab.restore_canvas(
            CanvasLayout::TimeTimeAndFlow,
            None,
            CanvasCollapseRestore {
                context: false,
                flow: false,
                heights: &[],
                collapsed_slots: &[],
            },
            Some(PaneSide::Time(1)),
            &[TIME.of(900_000), TICK.of(1_000)],
            LegendFold::default(),
        );
        let config = declaring(None, None);
        build_pending(&mut tab, &config);
        build_pending(&mut tab, &config);
        assert_eq!(tab.time_panes.len(), 2, "both charts were built");
        assert_eq!(tab.time_panes[0].series.state.spec(), &TIME.of(900_000));
        assert_eq!(
            tab.time_panes[1].series.state.spec(),
            &TICK.of(1_000),
            "the bottom chart opened on the rule the file kept for it"
        );
        assert_eq!(tab.time_panes[1].spec.selected_id(), TICK.id);
        assert_eq!(
            tab.focused_side(),
            PaneSide::Time(1),
            "and the saved focus names the bottom chart"
        );
    }

    #[test]
    fn canvas_restore_keeps_right_and_vertical_collapse_state() {
        let mut tab = tab();
        tab.restore_canvas(
            CanvasLayout::TimeTimeAndFlow,
            Some(0.42),
            CanvasCollapseRestore {
                context: false,
                flow: true,
                heights: &[0.4, 0.6],
                collapsed_slots: &[true, false],
            },
            Some(PaneSide::Flow),
            &[TIME.of(60_000), TIME.of(300_000)],
            LegendFold::default(),
        );
        assert!(tab.canvas.folds().1);
        assert!(tab.canvas.pane_collapsed(PaneSide::Time(0)));
        assert!(!tab.canvas.pane_collapsed(PaneSide::Time(1)));
        assert_eq!(tab.canvas.context_height_shares(), vec![0.4, 0.6]);
        assert_eq!(tab.canvas.context_collapsed_slots(), vec![true, false]);
        assert_eq!(tab.canvas.split_fraction, 0.42);
    }

    /// over the trader's file.
    #[test]
    fn a_restored_workspace_keeps_its_collapsed_column() {
        let mut tab = tab();
        tab.restore_canvas(
            CanvasLayout::TimeAndFlow,
            Some(0.42),
            CanvasCollapseRestore {
                context: true,
                flow: false,
                heights: &[],
                collapsed_slots: &[],
            },
            Some(PaneSide::Flow),
            &[],
            LegendFold {
                flow: false,
                time: false,
            },
        );
        assert!(
            tab.canvas.folds().0,
            "the workspace recorded a collapsed column and it opened expanded"
        );
        assert_eq!(
            tab.canvas.split_fraction, 0.42,
            "and the width it springs back to is the saved one"
        );
    }

    /// A layout with no flow pane has no column to put away, so the collapse
    /// flag must not decide its focus.
    ///
    /// Read the other way round, `Ctrl+0` on the Timeframe layout pointed
    /// focus at a pane nobody draws: `paper_hud_here` went false for the one
    /// chart on screen, so order entry, the ladder and the trade HUD all went
    /// dead — and with no split there is no rail to click to undo it.
    #[test]
    fn collapsing_never_takes_focus_off_the_only_chart_on_screen() {
        let mut tab = tab();
        tab.time_panes
            .push(TestPane::time(300, DEFAULT_TIME_INTERVAL_MS));
        tab.set_layout(CanvasLayout::TimeAndFlow);
        tab.focus = PaneSide::Flow;
        // The flow pane folded leaves the timeframe chart the only one drawn.
        assert!(tab.canvas.fold(true, true));

        assert_eq!(
            tab.focused_side(),
            PaneSide::Time(0),
            "the only chart drawn has to be the one the chrome speaks for"
        );
    }
}

/// A `Tab` is moved by value through the main thread's frames when a tab
/// opens. Holding its context charts inline made one weigh 116 KB, and
/// startup overflowed Windows' 1 MiB main-thread stack. Charts beyond the
/// flow pane belong on the heap.
#[test]
fn a_tab_keeps_its_context_charts_off_the_stack() {
    const BUDGET_BYTES: usize = 32 * 1024;
    let size = std::mem::size_of::<TestTab>();
    assert!(
        size <= BUDGET_BYTES,
        "Tab is {size} bytes, over its {BUDGET_BYTES}-byte budget; box the field that grew"
    );
}

/// BTCUSDT on a cent grid near $80k, with no book: the flow pane hands the engine
/// the tape's own price beside its grid, so the bucket folds up to a dollar.
#[test]
fn a_bitcoin_magnitude_tape_sizes_the_capture_bucket_without_a_book() {
    let mut tab = tab();
    let trades = [1, 3, 2, 5, 4, 6, 3, 7, 5, 8].map(|cents| 8_000_000 + cents);
    let trades = (0..)
        .zip(trades)
        .map(|(agg_id, price)| quantick_engine::Trade {
            agg_id,
            timestamp_ms: 1_000 + agg_id as i64 * 100,
            price: rust_decimal::Decimal::new(price, 2),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        });
    for trade in trades {
        tab.flow_pane.ingest_live_trade(&trade);
    }
    assert_eq!(
        tab.flow_pane.series.state.tape_price_step(),
        Some(rust_decimal::Decimal::new(1, 2))
    );
    assert_eq!(
        tab.tape_mut().base_capture_grouping_for_test(),
        rust_decimal::Decimal::ONE,
        "an $80k market folds its capture bucket up to a dollar, not its cent tick"
    );
}

/// A deal-counter reading from the feed reaches the panes, on the same drain
/// that carries the prints.
#[test]
fn a_deal_counter_reading_from_the_feed_reaches_the_panes() {
    let mut tab = tab();
    tab.port
        .events
        .push_back(FeedEvent::DealCounter(quantick_engine::DealSample {
            time_ms: 1_000,
            session_deals: 2_301_455,
        }));
    tab.drain_feed(0);
    let held = tab.flow_pane.series.state.deal_samples();
    assert_eq!(held.len(), 1, "the reading is held");
    assert_eq!(held[0].session_deals, 2_301_455);
}

/// Opening a context chart arms the overlay and builds nothing; the next
/// frame builds it seeded from the flow pane's market, with its backfill
/// boundary, and turned the way the flow chart is turned. Single builds none.
#[test]
fn the_first_context_chart_is_built_a_frame_later_seeded_and_turned_like_the_flow_chart() {
    use CanvasLayout::{Single, Time, TimeAndFlow};
    let config = declaring(None, None);
    for layout in [TimeAndFlow, Time, Single] {
        let mut tab = tab();
        let backfill = (1..=100).map(trade).collect();
        tab.port.events.push_back(FeedEvent::Backfilled(backfill));
        tab.drain_feed(0);
        tab.ingest_live_trade_at(&trade(101), 101);
        tab.flow_pane
            .price_view_mut(quantick_orderflow::LaneSide::Trail)
            .set_inverted(true);
        tab.set_layout(layout);
        assert!(
            tab.time_panes.is_empty(),
            "{layout:?}: the switch builds nothing"
        );
        let opens_one = layout != Single;
        let rebuilding = tab.loading.is_active(LoadingTask::BarRebuild);
        assert_eq!(
            rebuilding, opens_one,
            "{layout:?}: the overlay says what is coming"
        );

        build_pending(&mut tab, &config);
        if !opens_one {
            assert!(
                tab.time_panes.is_empty(),
                "the flow pane alone builds no chart"
            );
            continue;
        }
        let (flow, time) = (&tab.flow_pane.series.state, &tab.time_panes[0]);
        assert_eq!(
            time.series.state.trades().len(),
            flow.trades().len(),
            "{layout:?}: seeded"
        );
        assert_eq!(
            time.series.state.backfill_trade_count(),
            100,
            "{layout:?}: backfill"
        );
        assert!(
            time.price_view_of(quantick_orderflow::LaneSide::Trail)
                .is_inverted(),
            "{layout:?}: turned over like the flow chart"
        );
        assert!(
            !tab.loading.is_active(LoadingTask::BarRebuild),
            "{layout:?}: the overlay comes down with the work"
        );
    }
}

/// A tab opens wearing the layout its feed declares, the context chart on the
/// declared interval and the flow chart focused whenever it is drawn; a feed
/// that declares nothing leaves the flow pane alone.
#[test]
fn a_declared_layout_opens_on_its_interval_with_the_flow_chart_focused() {
    use CanvasLayout::{Single, Time, TimeAndFlow};
    type Row = (
        Option<DeclaredLayout>,
        Option<&'static str>,
        CanvasLayout,
        PaneSide,
        i64,
    );
    let rows: [Row; 3] = [
        (
            Some(DeclaredLayout::TimeAndFlow),
            None,
            TimeAndFlow,
            PaneSide::Flow,
            MINUTE,
        ),
        (
            Some(DeclaredLayout::Time),
            Some("time:5m"),
            Time,
            PaneSide::Time(0),
            5 * MINUTE,
        ),
        (None, Some("tick:7"), Single, PaneSide::Flow, MINUTE),
    ];
    for (declared, bars, layout, focused, interval_ms) in rows {
        let config = declaring(declared, bars);
        let mut tab = tab();
        tab.apply_feed_declared_layout(&config);
        build_pending(&mut tab, &config);
        assert_eq!(tab.canvas.layout, layout, "{declared:?}");
        assert_eq!(tab.focused_side(), focused, "{declared:?}: focus");
        let opened = tab.time_pane().map(|time| *time.series.state.spec());
        let wanted: Option<BarConfiguration> = (layout.shows_time()).then(|| TIME.of(interval_ms));
        assert_eq!(opened, wanted, "{declared:?}: the context chart's interval");
        assert_eq!(
            tab.flow_pane.series.state.spec(),
            &TICK.of(50),
            "{declared:?}"
        );
    }
}

/// The forming bar changes with every print and only its latest value is read,
/// so a batch of prints is one update per pane, not one per print.
#[test]
fn a_batch_of_prints_is_one_forming_bar_update_per_pane() {
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let sides = [PaneSide::Flow, PaneSide::Time(0)];
    let sent = |tab: &TestTab, side| tab.pane(side).indicator_worker.partial_updates_for_test();
    let before = sides.map(|side| sent(&tab, side));
    let batch = (700..710).map(trade).collect();
    tab.port.events.push_back(FeedEvent::LiveBatch(batch));
    tab.drain_feed(0);
    for (side, before) in sides.into_iter().zip(before) {
        assert_eq!(
            sent(&tab, side) - before,
            1,
            "ten prints are one update on {side:?}"
        );
    }
}

/// The connection overlay covers the pane still waiting, not a pane already
/// showing the venue's candles beside it.
#[test]
fn the_connection_overlay_covers_only_the_pane_still_waiting() {
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let at = |left, right| PixelRect {
        left,
        right,
        top: 0.0,
        bottom: 600.0,
    };
    tab.time_panes[0].drawn_at(at(0.0, 400.0));
    tab.flow_pane.drawn_at(at(408.0, 1_000.0));
    let candles = (0..120).map(|minute| candle(minute * MINUTE)).collect();
    assert!(tab.time_panes[0].install_history_prefix(candles));
    assert_eq!(
        tab.empty_panes_rect(),
        Some(CanvasRect::new(408.0, 0.0, 592.0, 600.0)),
        "the overlay covers the empty flow pane alone"
    );
}

/// Indicators stay hidden on every pane without bars or under the loading
/// overlay, keep showing on sibling panes that already have bars, and keep
/// their pane heights once bars arrive.
#[test]
fn pane_indicators_hide_while_loading_and_return_when_bars_arrive() {
    use quantick_chart::connection_state::OVERLAY_DELAY_MS;
    use quantick_chart::indicator_session::IndicatorSource;
    use quantick_chart::indicator_views::PaneSizing;
    use quantick_sources::feed_event::FeedConnectionState;

    let config = crate::tab::test_support::test_config();
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let at = |left, right| PixelRect {
        left,
        right,
        top: 0.0,
        bottom: 600.0,
    };
    tab.time_panes[0].drawn_at(at(0.0, 400.0));
    tab.flow_pane.drawn_at(at(408.0, 1_000.0));
    let dragged = PaneSizing::Manual(140.0);
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        let pane = tab.pane_mut(side);
        pane.add_indicator(IndicatorSource::Native {
            id: "native.cvd".to_owned(),
            values: Vec::new(),
        });
        pane.indicator_worker.flush();
        pane.apply_indicator_events();
        pane.indicators
            .visible_panes_mut()
            .next()
            .expect("cvd")
            .sizing = dragged;
    }

    let t0 = 1_000_000;
    tab.link.feed_connection = FeedConnectionState::Connecting;
    tab.observe_connection(&config, t0, None);
    tab.observe_connection(&config, t0 + OVERLAY_DELAY_MS + 1, None);
    assert!(tab.core.connection.overlay_owns_canvas());

    let cases = [
        ("loading whole canvas hides flow", PaneSide::Flow, false),
        ("loading whole canvas hides time", PaneSide::Time(0), false),
    ];
    for (label, side, expected) in cases {
        assert_eq!(tab.shows_pane_indicators(side), expected, "{label}");
    }

    // Time pane receives bars while flow pane still shows the loading screen.
    let candles = (0..120).map(|minute| candle(minute * MINUTE)).collect();
    assert!(tab.time_panes[0].install_history_prefix(candles));
    tab.observe_connection(&config, t0 + OVERLAY_DELAY_MS + 2, None);
    assert!(!tab.core.connection.overlay_owns_canvas());
    for (label, side, expected) in [
        (
            "time pane with bars keeps indicators",
            PaneSide::Time(0),
            true,
        ),
        (
            "empty flow pane under overlay hides indicators",
            PaneSide::Flow,
            false,
        ),
    ] {
        assert_eq!(tab.shows_pane_indicators(side), expected, "{label}");
    }

    // Flow pane receives bars: both panes show indicators with unchanged heights.
    let flow_candles = (0..60).map(|minute| candle(minute * MINUTE)).collect();
    assert!(tab.flow_pane.install_history_prefix(flow_candles));
    tab.observe_connection(&config, t0 + OVERLAY_DELAY_MS + 3, None);
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        assert!(
            tab.shows_pane_indicators(side),
            "{side:?} shows once loaded"
        );
        assert_eq!(
            tab.pane(side)
                .indicators
                .visible_panes()
                .next()
                .expect("cvd")
                .sizing,
            dragged,
            "{side:?} keeps its pane height"
        );
    }

    // Reconnecting while bars are already present keeps indicators visible.
    tab.link.feed_connection = FeedConnectionState::Reconnecting;
    tab.observe_connection(&config, t0 + OVERLAY_DELAY_MS + 4, None);
    assert!(tab.shows_pane_indicators(PaneSide::Flow));
    assert!(tab.shows_pane_indicators(PaneSide::Time(0)));
}

/// In the Time layout the focused pane's selector re-cuts the chart on
/// screen and not the hidden flow pane.
#[test]
fn the_focused_panes_selector_recuts_only_that_pane() {
    use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::Time);
    let flow_spec = *tab.flow_pane.series.state.spec();
    let pane = tab.focused_pane_mut();
    let time = SelectionCommand::Select(TIME.id);
    pane.spec.update(time, BarInputAvailability::ALL).unwrap();
    pane.spec.retain(TIME.of(5 * MINUTE));
    tab.apply_spec_changes();
    tab.apply_spec_changes();
    let recut = tab.time_panes[0].series.state.spec();
    assert_eq!(recut, &TIME.of(5 * MINUTE), "the chart on screen");
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &flow_spec,
        "not the hidden one"
    );
}

/// Back to Single hides the context chart without throwing its marks away,
/// and it keeps following the market, so showing it again never catches up.
#[test]
fn a_hidden_context_chart_keeps_its_marks_and_keeps_being_fed() {
    use quantick_drawings::{ChartPoint, DRAWING_TOOLS, RECTANGLE_TOOL_ID};
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    let tool = (DRAWING_TOOLS.into_iter())
        .find(|tool| tool.id() == RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    let marks = &mut tab.time_panes[0].drawings;
    marks.place(tool, ChartPoint::at_time(0.0, 99.0, None));
    marks.place(tool, ChartPoint::at_time(5.0, 101.0, None));
    assert_eq!(marks.items().len(), 1);

    tab.set_layout(CanvasLayout::Single);
    assert_eq!(
        tab.focused_side(),
        PaneSide::Flow,
        "a single canvas is the flow pane"
    );
    let held = |tab: &TestTab| tab.time_panes[0].series.state.trades().len();
    let before = held(&tab);
    tab.ingest_live_trade_at(&trade(700), 700);
    assert_eq!(held(&tab), before + 1, "a hidden chart keeps draining");

    tab.set_layout(CanvasLayout::TimeAndFlow);
    // Let the next frame build whatever the switch asked for: a rebuilt chart
    // would come back empty of marks, or as a second chart.
    build_pending(&mut tab, &declaring(None, None));
    assert_eq!(tab.time_panes.len(), 1, "the same chart, not a rebuilt one");
    let marks = tab.time_panes[0].drawings.items().len();
    assert_eq!(marks, 1, "its marks survived the round trip");
}

/// A rewound or switched source resets the tape through the tab: the market's
/// hold belongs to the timeline being thrown away. What else the reset forgets
/// is `pane_flow`'s `a_symbol_change_forgets_the_markets_hold_and_the_hands_stand_down`.
#[test]
fn a_market_reset_lets_go_of_the_tapes_hold() {
    use quantick_chart::connection_state::{ConnectionState, ConnectionTracker, Link};
    let mut tab = tab();
    let quiet = ConnectionState {
        link: Link::Quiet,
        ..ConnectionTracker::new().state()
    };
    tab.tape_mut().observe_market(quiet);
    assert!(tab.tape().cached_config().live_lane.market_held());
    tab.reset_market_state(false);
    assert!(!tab.tape().cached_config().live_lane.market_held());
}

/// One tape, two panes: the same trades reach both `ChartState`s, and
/// each cuts them by its own spec — which is the whole point of the split.
#[test]
fn one_tape_feeds_both_panes_and_each_cuts_it_its_own_way() {
    let mut tab = super::test_support::tab_with_history(200);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    build_pending(&mut tab, &crate::tab::test_support::test_config());

    let time = tab.time_pane().expect("time pane");
    assert_eq!(
        time.series.state.trades().len(),
        tab.flow_pane.series.state.trades().len(),
        "both panes hold the same tape"
    );
    assert_ne!(
        time.series.state.bars().len(),
        tab.flow_pane.series.state.bars().len(),
        "tick(1) and M1 cannot agree on a bar count over the same trades"
    );

    // And a live trade after the split reaches both of them.
    let flow_before = tab.flow_pane.series.state.trades().len();
    let time_before = (tab.time_pane().expect("time pane").series.state.trades()).len();
    let print = super::test_support::trade(500);
    tab.ingest_live_trade_at(&print, print.timestamp_ms);
    assert_eq!(tab.flow_pane.series.state.trades().len(), flow_before + 1);
    assert_eq!(
        (tab.time_pane().expect("time pane").series.state.trades()).len(),
        time_before + 1,
        "a pane off the drain path would silently fall behind the market"
    );
}

/// A press on a chart does not always move the focus to it.
#[test]
fn the_strip_stands_on_the_chart_that_sent_the_order_while_it_is_drawn() {
    use PaneSide::{Flow, Time};
    let mut tab = tab_with_context_panes(1);
    tab.set_layout(CanvasLayout::TimeAndFlow);
    for (sender, focus) in [(Time(0), Flow), (Flow, Time(0))] {
        tab.focus = focus;
        let (now, id) = (std::time::Instant::now(), tab.pane(sender).id);
        tab.paper.settle_lock_words(now, 0, Some(id));
        tab.paper.say_on_strip("too far", now);
        assert_eq!((tab.strip_side(), tab.focused_side()), (sender, focus));
    }
    tab.set_layout(CanvasLayout::Time);
    assert_eq!(tab.strip_side(), Time(0), "the sender is not drawn");
}
