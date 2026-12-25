//! The source drain on a real tab: an anchor's debt across a reset, how many
//! forming-bar updates each event sends, and what a wrong stage order loses.

use quantick_chart::style::ChartStyle;
use quantick_drawings::ChartPoint;
use quantick_sources::feed_event::FeedEvent;
use quantick_workspace::canvas_layout::{CanvasLayout, PaneIdAllocator};

use super::test_support::{TestTab, tab_on, test_config, trade};

/// The id the window would give the tab.
const TAB_ID: u64 = 0;

fn prints(start: u64, end: u64) -> Vec<quantick_engine::Trade> {
    (start..end).map(trade).collect()
}

fn anchor(tab: &TestTab) -> (f32, Option<i64>, bool) {
    let drawing = &tab.flow_pane.drawings.items()[0];
    (
        drawing.points[0].bar,
        drawing.points[0].time_ms,
        drawing.off_series,
    )
}

#[test]
fn source_drain_reset_retains_empty_anchor_debt_then_settles_populated_series() {
    let mut tab = tab_on(&test_config(), "binance", "TESTUSDT");
    tab.port
        .events
        .push_back(FeedEvent::Backfilled(prints(100, 250)));
    tab.drain_feed(TAB_ID);
    assert_eq!(tab.flow_pane.slots(), 3);
    let tool = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .unwrap();
    let pane = &mut tab.flow_pane;
    pane.drawings.place(tool, ChartPoint::at(1.5, 100.0));
    pane.drawings.place(tool, ChartPoint::at(2.5, 110.0));
    let mut times = [trade(175), trade(225)]
        .map(|trade| trade.timestamp_ms)
        .into_iter();
    pane.drawings
        .restamp(0, |point| point.time_ms = times.next());
    let before = anchor(&tab);
    assert_eq!(before, (1.5, Some(trade(175).timestamp_ms), false));
    tab.port.events.push_back(FeedEvent::Reset);
    tab.drain_feed(TAB_ID);
    assert_eq!(tab.flow_pane.slots(), 0);
    assert_eq!(anchor(&tab), before);
    tab.drain_feed(TAB_ID);
    assert_eq!(
        anchor(&tab),
        before,
        "empty drain cannot consume the anchor debt"
    );
    // One older bar shifts the same market instant from slot1 to slot2.
    tab.port
        .events
        .push_back(FeedEvent::Backfilled(prints(50, 250)));
    tab.drain_feed(TAB_ID);
    assert_eq!(tab.flow_pane.slots(), 4);
    let settled = anchor(&tab);
    assert_eq!(settled, (2.5, Some(trade(175).timestamp_ms), false));
    // A real user edit after settlement survives another empty drain: debt is gone.
    tab.flow_pane.drawings.items_mut()[0].points[0].bar = 3.25;
    tab.drain_feed(TAB_ID);
    assert_eq!(anchor(&tab), (3.25, Some(trade(175).timestamp_ms), false));
    eprintln!(
        "SOURCE_ANCHOR before={before:?} populated={settled:?} next_empty={:?}",
        anchor(&tab)
    );
}

#[test]
fn source_drain_intrinsic_and_final_publication_counts_are_literal() {
    let cases = [
        ("empty", vec![], 0),
        ("empty-live-batch", vec![FeedEvent::LiveBatch(vec![])], 0),
        (
            "live",
            vec![FeedEvent::Live(trade(101)), FeedEvent::Live(trade(102))],
            1,
        ),
        (
            "live-batch",
            vec![FeedEvent::LiveBatch(prints(101, 103))],
            1,
        ),
        ("backfill", vec![FeedEvent::Backfilled(prints(100, 160))], 1),
        ("empty-backfill", vec![FeedEvent::Backfilled(vec![])], 1),
        (
            "prepend",
            vec![FeedEvent::HistoryPrepended(prints(10, 20))],
            1,
        ),
        (
            "empty-prepend",
            vec![FeedEvent::HistoryPrepended(vec![])],
            1,
        ),
        (
            "opening-prepend",
            vec![FeedEvent::OpeningPrepended {
                trades: prints(10, 20),
                remaining: Some(0),
            }],
            1,
        ),
        ("reset", vec![FeedEvent::Reset], 2),
        (
            "live-reset",
            vec![FeedEvent::Live(trade(101)), FeedEvent::Reset],
            3,
        ),
        (
            "reset-live",
            vec![FeedEvent::Reset, FeedEvent::Live(trade(101))],
            3,
        ),
        (
            "backfill-live",
            vec![
                FeedEvent::Backfilled(prints(100, 160)),
                FeedEvent::Live(trade(160)),
            ],
            2,
        ),
    ];
    for (label, queued, expected) in cases {
        let mut tab = tab_on(&test_config(), "binance", "TESTUSDT");
        tab.set_layout(CanvasLayout::TimeAndFlow);
        // The context pane is built at the top of the next frame.
        let style = ChartStyle::default();
        tab.apply_pending_layout(TAB_ID, &test_config(), &style, &mut PaneIdAllocator::new());
        assert_eq!(tab.panes().count(), 2);
        let before: Vec<_> = tab
            .panes()
            .map(|(pane, side)| (side, pane.indicator_worker.partial_updates_for_test()))
            .collect();
        for event in queued {
            tab.port.events.push_back(event);
        }
        tab.drain_feed(TAB_ID);
        for (side, before) in before {
            let pane = tab.pane(side);
            let sent = pane.indicator_worker.partial_updates_for_test() - before;
            assert_eq!(
                sent, expected,
                "{label} {side:?}: intrinsic plus final publications"
            );
            eprintln!(
                "SOURCE_PUBLICATION case={label} pane={side:?} partial_sends={sent} trades={} partial={:?}",
                pane.series.state.trades().len(),
                pane.series.state.partial()
            );
        }
    }
}

#[test]
fn source_drain_same_interpreter_early_reanchor_leaves_real_coordinates_stale() {
    use quantick_chart_interaction::source_drain_plan::{SourceDrainPlan, SourceDrainStage::*};
    for early in [false, true] {
        let mut tab = tab_on(&test_config(), "binance", "TESTUSDT");
        tab.port
            .events
            .push_back(FeedEvent::Backfilled(prints(100, 250)));
        tab.drain_feed(TAB_ID);
        let tool = quantick_drawings::DRAWING_TOOLS
            .into_iter()
            .find(|tool| tool.id() == "rectangle")
            .unwrap();
        let pane = &mut tab.flow_pane;
        pane.drawings.place(tool, ChartPoint::at(1.5, 100.0));
        pane.drawings.place(tool, ChartPoint::at(2.5, 110.0));
        let mut times = [trade(175), trade(225)]
            .map(|trade| trade.timestamp_ms)
            .into_iter();
        pane.drawings
            .restamp(0, |point| point.time_ms = times.next());
        tab.port.events.push_back(FeedEvent::Reset);
        tab.drain_feed(TAB_ID);
        tab.drain_feed(TAB_ID);
        assert_eq!(anchor(&tab), (1.5, Some(18500), false));
        tab.port
            .events
            .push_back(FeedEvent::Backfilled(prints(50, 250)));
        if early {
            tab.drain_feed_test_order(
                TAB_ID,
                [
                    PrepareSymbol,
                    SettleReanchors,
                    ReceiveAvailable,
                    PublishLatestPartial,
                    LandGap,
                    TickDealRecording,
                ],
            );
        } else {
            tab.drain_feed_test_order(TAB_ID, SourceDrainPlan::stages());
        }
        assert_eq!(tab.flow_pane.slots(), 4);
        assert_eq!(
            anchor(&tab),
            (if early { 1.5 } else { 2.5 }, Some(18500), false)
        );
        tab.drain_feed(TAB_ID);
        assert_eq!(
            anchor(&tab),
            (2.5, Some(18500), false),
            "early schedule only catches up next drain"
        );
    }
}
