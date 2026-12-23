use super::*;

/// A source reset (replay seek, feed switch) flattens the simulated
/// position at the last mark and journals the round trip — the same
/// honesty contract the drawings' clear follows.
#[test]
fn a_source_reset_flattens_the_simulated_position_and_journals_it() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let dir = crate::scratch::ScratchDir::new("paper-app-reset");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());
    // No `set_symbol` here: the tab's own drain syncs the journal to its
    // symbol before reading a single event, which is what makes the
    // folder assertion below a proof of that wiring too.
    evt_tx
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    evt_tx.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);

    evt_tx.try_send(FeedEvent::Reset).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    assert!(
        app.active_tab().paper.status_cell().is_some(),
        "the realized history keeps the cell alive"
    );
    let files: Vec<_> = std::fs::read_dir(dir.join("TESTUSDT"))
        .expect("the flatten was journaled under the symbol's folder")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session, one history file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The paper panel used to keep a toast of its own: same lane along the
/// chart's bottom edge, 96px up instead of 44, on a 4-second clock
/// against the surface's 8. Two acknowledgements could therefore sit on
/// top of each other and disagree about how long one lasts. There is one
/// lane now, and a simulator message travels down it.
#[test]
fn a_paper_acknowledgement_reaches_the_windows_one_toast() {
    let (mut app, _commands) = app_with_history(50);
    assert!(app.surfaces.toast.model_state.message().is_none());

    app.runtime
        .tabs
        .runtime_mut(0)
        .paper
        .show_toast("SIM: dropped at the fill - no bid".to_owned());
    frame_tail::settle_paper_panels(
        &mut app.runtime.tabs,
        &mut app.surfaces.toast,
        Instant::now(),
    );

    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("SIM: dropped at the fill - no bid"),
        "the panel posts, the window's one toast shows it"
    );
    assert!(
        !app.surfaces.toast.model_state.offers_undo(),
        "a fill cannot be taken back, so no button pretends it can"
    );
}

/// A reset that could not be written leaves the entry live.
///
/// The old arrangement is still on disk and will still be restored, so
/// telling the trader "nothing saved yet" — and disabling the only control
/// that would let them try again — states the opposite of what is true.
#[test]
fn a_reset_that_failed_leaves_the_entry_live() {
    let (mut app, _commands) = app_with_history(50);
    // A path inside a directory that does not exist: the write fails,
    // which is the case a read-only home or a full disk produces.
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("reset-fails").join("nope.toml"));
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    app.runtime.workspace.files.session_mut().set_saved(true);

    app.commit_desk(DeskWrite::Forget);

    assert!(
        app.runtime.workspace.files.session().saved(),
        "a reset that did not happen must stay retryable"
    );
}

/// A position carried into a replay switch belongs to the session
/// that is ending: its forced flatten must journal under that
/// session's source, not the one the switch is about to install.
#[test]
fn a_replay_switch_flattens_under_the_session_that_owned_the_position() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = history_app(&ctx);
    let dir = crate::scratch::ScratchDir::new("switch-source-test");
    let print = |agg_id: u64, price: i64| quantick_engine::Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small ids") * 1000,
        price: rust_decimal::Decimal::from(price),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    {
        let paper = &mut app.active_tab_mut().paper;
        paper.redirect_history_dir(dir.path().to_path_buf());
        paper.set_symbol("SWITCHSRC");
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        assert!(
            paper.position_summary().is_some(),
            "a live position is open going into the switch"
        );
    }
    let text = "# quantick,csv,1\n# symbol=WINJ26\n# timezone=-03:00\n\
                    Date,Time,Price,Volume,Side\n\
                    2026-03-16,10:01:08.000,182035,12,B\n";
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("WINJ26_2026-03-16.csv"),
        text,
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    with_config(&mut app, |tab, config| {
        tab.open_replay(
            config,
            quantick_feed::ReplayRequest {
                session: std::sync::Arc::new(session),
                options: quantick_feed::ReplayOptions {
                    autoplay: false,
                    ..Default::default()
                },
            },
        )
    });
    let folder = dir.join("SWITCHSRC");
    let files: Vec<_> = std::fs::read_dir(&folder)
        .expect("the forced flatten journaled")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session file for the flattened trade");
    let parsed =
        quantick_sim::history::parse(&std::fs::read_to_string(files[0].path()).expect("readable"))
            .expect("valid history");
    assert_eq!(
        parsed.source,
        Some(quantick_sim::history::SessionSource::Live),
        "the live session's trade files as live, not under the replay"
    );
    assert_eq!(parsed.trades.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chart cut by trades carries no venue candle until the trader asks —
/// and then carries the venue's own minutes, unfolded.
///
/// The default half is the important one: a tick chart has always opened
/// on the prints this session saw, and a candle appearing in front of them
/// unasked would be this change taking a decision that is the trader's.
#[test]
fn a_chart_cut_by_trades_takes_the_venue_lead_in_only_when_asked() {
    let ctx = egui::Context::default();
    let (mut app, events, _commands) = history_app(&ctx);
    events
        .try_send(FeedEvent::OhlcvHistory {
            interval_ms: quantick_sources::ohlcv::OHLCV_BASE_INTERVAL_MS,
            bars: venue_history(120),
            slice: quantick_sources::ohlcv::OhlcvSlice::Last { complete: true },
        })
        .unwrap();
    app.drain_tabs();

    let tab = app.active_tab();
    assert_eq!(
        tab.pane(PaneSide::Time(0)).seam_slot(),
        120,
        "the time pane wears the prefix, as it always has"
    );
    assert_eq!(
        tab.flow_pane.seam_slot(),
        0,
        "and the tick chart beside it is untouched by default"
    );

    app.runtime.history.venue_lead_in = true;
    app.drain_tabs();
    assert_eq!(
        app.active_tab().flow_pane.seam_slot(),
        120,
        "switched on, the tick chart carries the venue's own minutes"
    );
    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).seam_slot(),
        120,
        "and the time pane is unaffected by a switch that is not about it"
    );

    app.runtime.history.venue_lead_in = false;
    app.drain_tabs();
    assert_eq!(
        app.active_tab().flow_pane.seam_slot(),
        0,
        "and switching it back off takes them away again"
    );
}

/// Closing a tab ends that market's paper-trading session, and the
/// simulator's honesty contract says a session ends in a labeled,
/// journaled flatten — never by vanishing with its window. Everything
/// else a tab owns can simply be dropped; an open position is state the
/// user created, so it is the one thing `Tab::close` has to settle.
#[test]
fn closing_a_tab_flattens_and_journals_its_simulated_position() {
    let ctx = egui::Context::default();
    let (mut app, _cmd_rx) = app_with_history(50);
    let ends = open_second_tab(&mut app, &ctx, "ETHUSDT");
    let dir = crate::scratch::ScratchDir::new("paper-tab-close");
    app.active_tab_mut()
        .paper
        .redirect_history_dir(dir.path().to_path_buf());

    // A filled position on the second tab: backfill seeds the mark, the
    // toolbar queues the order, the next live print fills it.
    ends.events
        .try_send(FeedEvent::Backfilled(vec![trade(2)]))
        .unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    app.apply_toolbar_action(ToolbarAction::PaperBuy);
    ends.events.try_send(FeedEvent::Live(trade(4))).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    assert!(
        app.active_tab().paper.status_cell().is_some(),
        "this proof needs an open simulated position to lose"
    );

    app.apply_tab_action(TabAction::Close(1));

    assert_eq!(app.runtime.tabs.len(), 1, "the tab is gone");
    let files: Vec<_> = std::fs::read_dir(dir.join("ETHUSDT"))
        .expect("the flatten was journaled under the closed tab's symbol")
        .flatten()
        .collect();
    assert_eq!(files.len(), 1, "one session, one history file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A trade action reaches the active tab's desk and the window's journal:
/// the order rests in that tab's account, and the record names the hand
/// that asked. What the handler answers - brackets, refusals, cancels and
/// the journal's payload - is `quantick-control-handlers`' to test.
#[test]
fn a_trade_action_reaches_the_active_desk_and_the_journal() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(40);
    run_frame(&mut app, &ctx);
    let mark = app
        .active_tab()
        .paper
        .mark_price()
        .expect("the history seeded a price");

    let placed = app
        .control_action(
            quantick_control_handlers::trade::PLACE_CAPABILITY_ID,
            quantick_control_handlers::trade::CAPABILITY_VERSION,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            serde_json::json!({
                "side": "buy",
                "kind": "limit",
                "quantity": "1",
                "price": (mark - rust_decimal::Decimal::ONE).to_string(),
            }),
        )
        .expect("the action dispatches");
    assert_eq!(placed["accepted"], true, "{placed}");
    assert_eq!(
        app.active_tab().paper.working_orders().len(),
        1,
        "the order rests in the active tab's account"
    );

    let events = app
        .control
        .control_access
        .as_ref()
        .unwrap()
        .journal()
        .read(1, 64, 1 << 20)
        .events;
    let recorded = events
        .iter()
        .find(|event| event.kind.as_str() == "trade.order.placed")
        .expect("the call journaled");
    assert_eq!(
        recorded.actor.as_ref().expect("an actor is recorded").kind,
        quantick_control::envelope::ActorKind::HumanUi
    );

    // The lend resolves the window's bound workspace after a rebind to
    // another native viewport, as presenting a second window does.
    let second = egui::ViewportId::from_hash_of("second-native-window");
    app.presentation.rebind(&app.runtime, second).unwrap();
    app.control_action(
        quantick_control_handlers::trade::FLATTEN_CAPABILITY_ID,
        quantick_control_handlers::trade::CAPABILITY_VERSION,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({}),
    )
    .expect("the flatten dispatches");
    assert!(
        app.active_tab().paper.working_orders().is_empty(),
        "the flatten reached the same desk"
    );
}

/// The report window asks for every close the frame journaled, in that
/// frame.
///
/// The host re-reads its report by itself only for the calls it shadows
/// (`on_trade`). A close journaled by a core method reached
/// through `DerefMut` only raises the account's flag, and `settle` answers
/// it. The simulator closes on prints, so the core's own `on_trade` stands in
/// here for every such method: the close is queued through `dispatch` and
/// filled by a print the host never sees.
#[test]
fn an_open_report_asks_for_a_close_in_the_frame_that_journaled_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    let dir = crate::scratch::ScratchDir::new("paper-report-same-frame");
    let print = |agg_id: u64, price: i64| quantick_engine::Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small ids") * 1000,
        price: rust_decimal::Decimal::from(price),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    {
        let symbol = app.active_tab().core.symbol.clone();
        let paper = &mut app.active_tab_mut().paper;
        paper.redirect_history_dir(dir.path().to_path_buf());
        paper.set_symbol(&symbol);
        paper.seed(&print(0, 100));
        paper.market(quantick_engine::Side::Buy);
        paper.on_trade(&print(1, 100));
        assert!(paper.position_summary().is_some(), "a position is open");
        let (state, env) = paper.report_parts();
        state.open(&env);
        paper.land_report();
    }
    run_frame(&mut app, &ctx);
    let painted = |app: &QuantickApp| {
        app.active_tab()
            .paper
            .report_state()
            .snapshot()
            .map(|snapshot| snapshot.rows.len())
    };
    assert_eq!(painted(&app), Some(0), "the report painted, empty");

    {
        let account = app.active_tab_mut().paper.core_mut();
        let events = account.dispatch(quantick_trading::Command::ClosePosition);
        assert!(events.is_empty(), "the close waits for the next print");
        quantick_paper::PaperAccount::on_trade(account, &print(2, 105));
    }
    run_frame(&mut app, &ctx);
    assert_eq!(painted(&app), Some(0), "the old report stays on screen");
    app.active_tab_mut().paper.land_report();
    assert_eq!(
        painted(&app),
        Some(1),
        "the frame that journaled the close asked for the new report"
    );
}
