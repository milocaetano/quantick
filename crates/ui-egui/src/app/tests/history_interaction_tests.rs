use super::*;

/// The pointer at `at`, then a wheel notch that zooms.
fn wheel_at(at: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 80.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

#[test]
fn input_and_an_unfinished_drawing_survive_publication_on_every_pane() {
    let (mut app, events, _commands, _book) = test_app();
    let tab_id = app.runtime.tabs.active_id();
    events
        .try_send(FeedEvent::Backfilled(
            (350_000..400_000).map(trade).collect(),
        ))
        .unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    let mut h = app_harness(app, TEST_WINDOW);
    for (first, side) in [
        (250_000, crate::pane::PaneSide::Flow),
        (150_000, crate::pane::PaneSide::Time(0)),
        (50_000, crate::pane::PaneSide::Time(1)),
    ] {
        for pane in h.state_mut().active_tab_mut().panes_mut() {
            pane.hold_history_publication(true);
        }
        let tab = h.state_mut().active_tab_mut();
        tab.loading.begin(LoadingTask::History);
        events
            .try_send(FeedEvent::HistoryPrepended(
                (first..first + 100_000).map(trade).collect(),
            ))
            .unwrap();
        tab.drain_feed(tab_id);
        let pane = tab.pane(side);
        assert!(pane.history_pending());
        let chart = pane.frame.chart_rect.unwrap().egui();
        let at = chart.min + chart.size() * egui::vec2(0.4, 0.4);
        let old_zoom = pane.model.viewport.px_per_bar();
        step_with(&mut h, [wheel_at(at)]);
        let pane = h.state().active_tab().pane(side);
        let zoom = pane.model.viewport.px_per_bar();
        assert_ne!(zoom, old_zoom);
        let gutter = pane.frame.price_gutter.unwrap().egui();
        drag_on(
            &mut h,
            gutter.center(),
            gutter.center() - egui::vec2(0.0, 32.0),
        );
        let pane = h.state().active_tab().pane(side);
        let price = pane.price_view.resolve((0.0, 0.0));
        assert!(!pane.price_view.is_auto());
        // Context charts on one bar rule hold one set: the last pane's line is here too.
        let held = pane.drawings.items().len();
        let app = h.state_mut();
        app.surfaces
            .toolrail
            .arm(Tool::Drawing(drawing_tool("trend-line")));
        click_at(&mut h, at);
        let tab = h.state().active_tab();
        let anchor = tab
            .pane(side)
            .drawings
            .draft()
            .expect("first click starts the draft")
            .points[0];
        let focus = h.ctx.memory(|memory| memory.focused());
        assert!(
            tab.pane(side).history_pending(),
            "the inputs preceded publication"
        );
        for pane in h.state_mut().active_tab_mut().panes_mut() {
            pane.hold_history_publication(false);
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.state().active_tab().pane(side).history_pending() {
            h.step();
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        let pane = h.state().active_tab().pane(side);
        assert_eq!(pane.series.state.trades()[0].agg_id, first);
        assert_eq!(pane.model.viewport.px_per_bar(), zoom);
        assert_eq!(pane.price_view.resolve((0.0, 0.0)), price);
        let published = pane
            .drawings
            .draft()
            .expect("publication keeps the draft")
            .points[0];
        assert_eq!(published.time_ms, anchor.time_ms);
        assert_eq!(published.price, anchor.price);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), focus);
        click_at(&mut h, at + egui::vec2(35.0, 20.0));
        let pane = h.state().active_tab().pane(side);
        assert!(pane.drawings.draft().is_none());
        assert_eq!(pane.drawings.items().len(), held + 1);
    }
}

#[test]
fn a_held_chart_drag_survives_repeated_history_publications() {
    let (mut app, events, _commands, _book) = test_app();
    let tab_id = app.runtime.tabs.active_id();
    events
        .try_send(FeedEvent::Backfilled(
            (350_000..400_000).map(trade).collect(),
        ))
        .unwrap();
    app.active_tab_mut().drain_feed(tab_id);
    app.active_tab_mut().core.history_step = 100_000;
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    let mut h = app_harness(app, TEST_WINDOW);
    for (first, side) in [
        (250_000, crate::pane::PaneSide::Flow),
        (150_000, crate::pane::PaneSide::Time(0)),
        (50_000, crate::pane::PaneSide::Time(1)),
    ] {
        // An hour of tape is met by the page below, so each run ends on it
        // and publishes.
        with_config(h.state_mut(), |tab, config| {
            tab.load_history(
                config,
                quantick_sources::history_reach::HistoryReach::Hours(1),
            )
        });
        h.run_steps(2);
        let chart = h
            .state()
            .active_tab()
            .pane(side)
            .frame
            .chart_rect
            .unwrap()
            .egui();
        let start = chart.min + chart.size() * egui::vec2(0.2, 0.2);
        let held = start + egui::vec2(16.0, 0.0);
        let moved = |at| vec![egui::Event::PointerMoved(at)];
        step_with(
            &mut h,
            [
                vec![
                    egui::Event::PointerMoved(start),
                    pointer_button(start, true),
                ],
                moved(held),
            ],
        );
        let pane = h.state().active_tab().pane(side);
        assert!(
            !pane.model.viewport.follows_live(),
            "the pending request must accept the drag"
        );
        let distance = pane.slots() as f32 - pane.model.viewport.right_edge_bar(pane.slots());
        events
            .try_send(FeedEvent::HistoryPrepended(
                (first..first + 100_000).map(trade).collect(),
            ))
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            step_with(&mut h, [moved(held)]);
            if !h.state().active_tab().flow_pane.history_pending() {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        let pane = h.state().active_tab().pane(side);
        assert_eq!(pane.series.state.trades()[0].agg_id, first);
        assert!(
            (pane.slots() as f32 - pane.model.viewport.right_edge_bar(pane.slots()) - distance)
                .abs()
                < 0.001,
            "publication preserves the held gesture's current view"
        );
        let end = held + egui::vec2(16.0, 0.0);
        step_with(&mut h, [moved(end), vec![pointer_button(end, false)]]);
        let pane = h.state().active_tab().pane(side);
        assert!(
            pane.slots() as f32 - pane.model.viewport.right_edge_bar(pane.slots()) > distance,
            "the same gesture still moves after publication"
        );
    }
}

#[test]
fn history_wait_keeps_chart_drag_zoom_price_and_drawing_input_available() {
    let (mut app, _commands) = app_with_history(400);
    app.active_tab_mut().loading.begin(LoadingTask::History);
    let mut h = app_harness(app, TEST_WINDOW);
    let chart = h
        .state()
        .active_tab()
        .flow_pane
        .frame
        .chart_rect
        .unwrap()
        .egui();
    for fraction in [egui::vec2(0.2, 0.15), egui::vec2(0.7, 0.7)] {
        let start = chart.min + chart.size() * fraction;
        let before = right_edge(h.state());
        drag_on(&mut h, start, start + egui::vec2(32.0, 0.0));
        assert!(
            right_edge(h.state()) < before,
            "history must leave drag input available at {start:?}"
        );
        // Past the lane divider the wheel zooms the lane's window instead.
        let zoom = |app: &QuantickApp| {
            (
                app.active_tab().flow_pane.model.viewport.px_per_bar(),
                app.active_tab().tape().live_lane_window(),
            )
        };
        let before = zoom(h.state());
        step_with(&mut h, [wheel_at(start)]);
        assert_ne!(
            zoom(h.state()),
            before,
            "history must leave zoom input available"
        );
    }
    let gutter = h
        .state()
        .active_tab()
        .flow_pane
        .frame
        .price_gutter
        .unwrap()
        .egui();
    drag_on(
        &mut h,
        gutter.center(),
        gutter.center() - egui::vec2(0.0, 40.0),
    );
    let app = h.state_mut();
    assert!(!app.active_tab().flow_pane.price_view.is_auto());
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    click_at(&mut h, chart.min + chart.size() * egui::vec2(0.25, 0.2));
    let app = h.state();
    assert_eq!(
        app.active_tab().flow_pane.drawings.items().len(),
        1,
        "a real click places the drawing during history wait"
    );
    assert!(app.active_tab().loading.is_active(LoadingTask::History));
}
