use super::*;

fn prints(start: u64, end: u64) -> Vec<quantick_engine::Trade> {
    (start..end).map(trade).collect()
}

fn finish_indicator_commands(pane: &mut pane::ChartPane) {
    let (tx, rx) = std::sync::mpsc::channel();
    pane.indicator_worker
        .send(quantick_chart::indicator_session::WorkerCommand::Flush(tx));
    assert_eq!(
        pane.indicator_worker.await_reply(&rx),
        Some(()),
        "actual worker publication acknowledgement"
    );
    pane.apply_indicator_events();
}

#[test]
fn source_drain_same_interpreter_early_publication_omits_the_actual_worker_preview() {
    use quantick_chart_interaction::source_drain_plan::{SourceDrainPlan, SourceDrainStage::*};
    for early in [false, true] {
        let (mut app, events, _commands, _book) = test_app();
        let tab_id = app.runtime.tabs.active_id();
        let pane = &mut app.active_tab_mut().flow_pane;
        pane.add_indicator(quantick_chart::indicator_session::IndicatorSource::Script {
            name: "drain_close.js".to_owned(),
            text: "indicator(\"Drain close\");\nplot(close[0], \"close\");".to_owned(),
        });
        finish_indicator_commands(pane);
        assert_eq!(pane.indicators.all().len(), 1);
        assert!(pane.indicators.all()[0].error.is_none());
        assert!(pane.indicators.all()[0].preview.is_none());
        let before = pane.indicator_worker.partial_updates_for_test();
        events
            .try_send(FeedEvent::LiveBatch(prints(101, 103)))
            .unwrap();
        if early {
            app.active_tab_mut().drain_feed_test_order(
                tab_id,
                [
                    PrepareSymbol,
                    PublishLatestPartial,
                    ReceiveAvailable,
                    LandGap,
                    SettleReanchors,
                    TickDealRecording,
                ],
            );
        } else {
            app.active_tab_mut()
                .drain_feed_test_order(tab_id, SourceDrainPlan::stages());
        }
        let pane = &mut app.active_tab_mut().flow_pane;
        assert_eq!(pane.series.state.trades().len(), 2);
        let partial = pane.series.state.partial().unwrap();
        assert_eq!(
            (partial.open, partial.close, partial.close_time),
            (Decimal::new(1001, 1), Decimal::new(1002, 1), 11200)
        );
        assert_eq!(
            pane.indicator_worker.partial_updates_for_test() - before,
            usize::from(!early)
        );
        finish_indicator_commands(pane);
        let view = &pane.indicators.all()[0];
        assert!(view.error.is_none(), "{:?}", view.error);
        if early {
            assert!(
                view.preview.is_none(),
                "ingress occurred but the worker received no latest partial"
            );
        } else {
            assert_eq!(view.preview.as_ref().unwrap().values, vec![100.2]);
        }
    }
}

/// #480 A3 on a dense drain, counted rather than timed: walking the
/// validated source-drain plan allocates nothing, and a drain driven by the
/// plan does exactly the heap work of the same six stages listed by hand, so
/// the stage adapter adds no work over the drain it replaced.
#[test]
fn the_source_drain_plan_adds_no_heap_work_to_a_dense_drain() {
    use quantick_chart_interaction::source_drain_plan::{
        SourceDrainPlan, SourceDrainStage, SourceDrainStage::*,
    };
    const BY_HAND: [SourceDrainStage; 6] = [
        PrepareSymbol,
        ReceiveAvailable,
        PublishLatestPartial,
        LandGap,
        SettleReanchors,
        TickDealRecording,
    ];
    let before = crate::work_meter::tally();
    for _ in 0..1_000 {
        for stage in SourceDrainPlan::stages() {
            std::hint::black_box(stage);
        }
    }
    let walk = crate::work_meter::tally().since(before);
    assert_eq!((walk.allocs, walk.reallocs), (0, 0), "{walk:?}");

    let drain_work = |planned: bool| {
        let (mut app, events, _commands, _book) = test_app();
        let tab_id = app.runtime.tabs.active_id();
        events
            .try_send(FeedEvent::Backfilled(prints(1, 8_001)))
            .unwrap();
        app.active_tab_mut().drain_feed(tab_id);
        events
            .try_send(FeedEvent::LiveBatch(prints(8_001, 8_513)))
            .unwrap();
        let slots = app.active_tab().flow_pane.slots();
        let before = crate::work_meter::tally();
        if planned {
            app.active_tab_mut().drain_feed(tab_id);
        } else {
            app.active_tab_mut().drain_feed_test_order(tab_id, BY_HAND);
        }
        let work = crate::work_meter::tally().since(before);
        assert!(slots > 80, "a dense series before the live batch");
        assert!(
            app.active_tab().flow_pane.slots() > slots,
            "the live batch landed in the drain being counted"
        );
        work
    };
    // One discarded run, so a lazily initialised global is not charged to
    // whichever variant happens to run first.
    drain_work(true);
    let planned = drain_work(true);
    let by_hand = drain_work(false);
    assert_eq!(
        (planned.allocs, planned.alloc_bytes, planned.reallocs),
        (by_hand.allocs, by_hand.alloc_bytes, by_hand.reallocs),
        "planned {planned:?} against by-hand {by_hand:?}"
    );
}
