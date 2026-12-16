use super::*;

/// The market clock `chart.summary` reads a pane's time rule on, per tab.
fn summary_clocks(app: &QuantickApp) -> Vec<(u64, Option<i64>)> {
    let window: &crate::app::ControlWindow = app;
    let mut clocks = Vec::new();
    quantick_control_handlers::chart::visit_chart_panes(window, &mut |entry, _| {
        clocks.push((entry.tab_id, entry.market_clock_ms));
    });
    clocks
}

/// Only the tab on screen has its market clock advanced each frame, so a
/// tab behind it reads its time rule on its trades' own time rather than on
/// a clock stopped the frame it was last drawn.
#[test]
fn a_background_tab_summary_reads_its_trades_time_not_a_stopped_clock() {
    let (mut app, _events, _commands, _book) = test_app();
    let first = app.runtime.tabs.active_id();
    app.active_tab_mut()
        .flow_pane
        .set_spec(quantick_engine::BarSpec::Time(60_000));
    app.active_tab_mut().ingest_live_trade_at(&trade(1), 10_000);
    app.active_tab_mut().update_tape_clock_at(10_000);
    app.active_tab_mut().update_tape_clock_at(17_000);
    let on_screen = summary_clocks(&app);
    assert!(
        on_screen
            .iter()
            .any(|&(tab, clock)| tab == first && clock.is_some()),
        "{on_screen:?}"
    );

    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "SECOND".to_owned(), None);
    assert_ne!(
        app.runtime.tabs.active_id(),
        first,
        "the new tab is on screen"
    );
    let behind = summary_clocks(&app);
    let first_clocks: Vec<_> = behind.iter().filter(|(tab, _)| *tab == first).collect();
    assert!(!first_clocks.is_empty());
    assert!(
        first_clocks.iter().all(|(_, clock)| clock.is_none()),
        "{behind:?}"
    );

    let pane = app.runtime.tabs.by_id(first).unwrap().flow_pane.id;
    let mut clock = Some(0);
    let window: &crate::app::ControlWindow = &app;
    quantick_control_handlers::chart::visit_chart_pane(window, first, pane, &mut |entry| {
        clock = entry.market_clock_ms;
    })
    .unwrap();
    assert_eq!(clock, None, "the one-pane read agrees");
}
