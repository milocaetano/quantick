use super::bare_canvas::app_with_history;
use super::*;
use crate::workspace_store::WorkspacePick;
#[test]
fn bundle_baseline_refused_import_still_flushes_pending_layouts() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let layout = crate::scratch::ScratchFile::new("bundle-preflush", "layouts.toml");
    app.runtime.workspace.set_layouts_path(layout.to_path_buf());
    app.runtime.workspace.layouts_mut().set_blocked(false);
    app.runtime
        .workspace
        .layouts_mut()
        .mark_changed(std::time::Instant::now());
    let input = crate::scratch::ScratchFile::new("bundle-invalid", "future.qws.toml");
    std::fs::write(&input, "version = 99\n").unwrap();
    assert!(!layout.exists());
    let recent = app.runtime.workspace.session().recent().to_vec();
    app.workspace_bundle_adapter().import_workspace_from(&input);
    assert!(layout.is_file());
    assert!(!app.runtime.workspace.layouts().is_dirty());
    assert_eq!(app.runtime.workspace.session().recent(), recent);
}

#[test]
fn bundle_baseline_export_continues_after_workspace_save_fails() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let blocker = crate::scratch::ScratchDir::new("bundle-save-blocker");
    app.runtime
        .workspace
        .set_ui_state_path(blocker.to_path_buf());
    let output = crate::scratch::ScratchFile::new("bundle-best-effort", "export.qws.toml");
    app.workspace_bundle_adapter().export_workspace_to(&output);
    assert!(blocker.is_dir());
    assert!(output.is_file());
    assert_eq!(
        app.runtime.workspace.session().recent(),
        [output.to_string_lossy().into_owned()]
    );
}

/// The whole point of the feature, end to end inside a running app:
/// export a cockpit, change it, open the file back, and the cockpit the
/// trader saved is the cockpit on screen.
///
/// Under test every store resolves to a per-process scratch home
/// (`store_home::test_path`), so this touches no real documents folder.
#[test]
fn a_cockpit_exported_from_the_app_comes_back_when_it_is_opened() {
    let (mut app, _evt, _cmd, _book) = test_app();
    // A cockpit worth keeping: a layer off, a symbol added, a rail
    // favourite — three different stores.
    app.added_symbols.add("binance", "WINQ26");
    symbols_file::save(app.runtime.workspace.symbols_path(), &app.added_symbols)
        .expect("symbols written");
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    app.workspace_save_adapter().save_workspace("test");

    let file = crate::scratch::ScratchFile::new("app-bundle", "workspace.qws.toml");
    app.workspace_bundle_adapter().export_workspace_to(&file);
    assert!(file.is_file(), "the export reached the disk");
    assert_eq!(
        app.runtime.workspace.session().recent().len(),
        1,
        "and the file joined the Open-recent menu"
    );

    // Now undo all of it, the way a trader rearranging their screen would.
    app.added_symbols.remove("binance", "WINQ26");
    symbols_file::save(app.runtime.workspace.symbols_path(), &app.added_symbols)
        .expect("symbols written");
    app.surfaces.toolrail.set_favorites(&[]);
    app.workspace_save_adapter().save_workspace("test");
    assert!(!app.added_symbols.contains("binance", "WINQ26"));

    let editing = app.runtime.layout_state().layouts().active_id();
    app.layout_adapter().begin_layout_rename(editing);
    app.layout_adapter()
        .apply_strip_action(crate::layout_strip::StripAction::Delete(editing));
    assert!(app.surfaces.layout_dialogs.model_state.rename().is_some());
    assert_eq!(
        app.surfaces.layout_dialogs.model_state.pending_delete(),
        Some(editing)
    );
    app.workspace_bundle_adapter().import_workspace_from(&file);
    assert!(app.surfaces.layout_dialogs.model_state.rename().is_none());
    assert!(
        app.surfaces
            .layout_dialogs
            .model_state
            .pending_delete()
            .is_none()
    );

    assert!(
        app.added_symbols.contains("binance", "WINQ26"),
        "the added symbol came back"
    );
    assert_eq!(
        app.workspace_state().starred_tool_ids(),
        vec!["measure".to_owned()],
        "and so did the toolbar favourite"
    );
    let _ = std::fs::remove_file(&file);
}

/// Opening a workspace *replaces* the tab strip rather than growing it.
///
/// `restore_workspace` was written for startup, where tab zero is already
/// the file's first market. Mid-session it is whatever the trader was
/// looking at, so adopting it would leave one market carrying another's
/// name — and every other saved tab would be opened on top of the ones
/// already there, multiplying the strip and the live feeds with it.
#[test]
fn opening_a_workspace_replaces_the_tab_strip_instead_of_growing_it() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    assert_eq!(app.runtime.tabs.len(), 2, "the trader has two markets open");

    // A saved workspace naming one market, and not the one on screen.
    let config = app.config.clone();
    app.arrangement_adapter().restore_workspace(
        ui_state::Workspace::new(
            true,
            None,
            0,
            vec![ui_state::SavedTab::new(
                "binance",
                "TESTUSDT",
                crate::config::DeclaredLayout::Flow,
                "tick:50",
            )],
            None,
        )
        .restore(&config),
    );

    assert_eq!(
        app.runtime.tabs.len(),
        1,
        "the strip is the workspace's, not the workspace on top of what was there"
    );
    assert_eq!(app.runtime.tabs[0].symbol, "TESTUSDT");
    assert!(
        app.runtime.tabs.active_index() < app.runtime.tabs.len(),
        "and the active index points at a tab that exists"
    );
}

#[test]
fn saved_workspace_restores_both_right_and_vertical_rails() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("pane-rails"));
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let upper = app.active_tab().pane(PaneSide::Time(0)).id;
    let lower = app.active_tab().pane(PaneSide::Time(1)).id;
    app.control_action(
        "layout.pane.resize_pair",
        1,
        crate::control::ActionOrigin::Human,
        serde_json::json!({"upper_pane_id": upper.to_string(), "lower_pane_id": lower.to_string(), "fraction": "0"}),
    ).unwrap();
    assert!(app.active_tab_mut().canvas.fold(true, true));
    run_frame(&mut app, &ctx);
    app.workspace_save_adapter().save_workspace("test");
    let saved = ui_state::load(app.runtime.workspace.ui_state_path());
    assert!(saved.tabs[0].flow_collapsed);
    assert_eq!(saved.tabs[0].context_panes_collapsed, vec![true, false]);
    let config = app.config.clone();
    app.arrangement_adapter()
        .restore_workspace(saved.restore(&config));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(app.active_tab().canvas.folds().1);
    assert!(app.active_tab().canvas.pane_collapsed(PaneSide::Time(0)));
    assert!(!app.active_tab().canvas.pane_collapsed(PaneSide::Time(1)));
    assert!(
        app.active_tab()
            .pane(PaneSide::Time(0))
            .frame
            .area
            .is_none()
    );
    assert!(
        app.active_tab()
            .pane(PaneSide::Time(1))
            .frame
            .area
            .is_some()
    );
    assert!(app.active_tab().flow_pane.frame.area.is_none());
}

/// The all-or-nothing rule where the trader actually meets it: a bad file
/// leaves the screen exactly as it was, and says so.
#[test]
fn opening_a_file_that_is_not_a_workspace_changes_nothing_on_screen() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    let before = app.workspace_state().starred_tool_ids();

    let file = crate::scratch::ScratchFile::new("app-bad-bundle", "workspace.qws.toml");
    std::fs::write(&file, "version = 99\nname = \"from tomorrow\"\n").unwrap();
    app.workspace_bundle_adapter().import_workspace_from(&file);

    assert_eq!(
        app.workspace_state().starred_tool_ids(),
        before,
        "the cockpit is untouched"
    );
    let _ = std::fs::remove_file(&file);
}

/// A workspace save must carry the trader's *pick* and nothing else.
///
/// The failure this guards is quiet and expensive: a validation run under
/// `QUANTICK_REPLAY_DIR`, or any run that merely accepted the default
/// home, writing that path into `ui-state.toml` on exit and replacing the
/// folder a trader spends every morning in.
#[test]
fn a_workspace_save_never_invents_a_replay_folder() {
    let (app, _evt, _cmd, _book) = test_app();
    assert_eq!(
        app.workspace_state().capture_workspace().replay_folder,
        None,
        "nothing was chosen, so nothing is stored"
    );
}

/// And when there *is* a pick, every save carries it — a save that dropped
/// it would send the browser back to nowhere on the next launch.
#[test]
fn a_workspace_save_carries_the_pick_that_was_made() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.surfaces.replay_browser =
        crate::surfaces::replay_browser::ReplayBrowser::new_browser(Some("D:/tape"), None);
    assert_eq!(
        app.workspace_state()
            .capture_workspace()
            .replay_folder
            .as_deref(),
        Some("D:/tape")
    );
}

/// The user's retest flow end to end in the app: a sell preset with the
/// retest option armed on a region, a force bar cutting below it, the
/// limit resting at the cut edge — then the tape reaching the target
/// first, the order removing itself, and the badge saying so.
#[test]
fn a_cut_with_the_retest_preset_rests_a_limit_and_cancels_at_the_target() {
    fn print(app: &mut QuantickApp, id: &mut u64, price: &str) {
        *id += 1;
        let trade = quantick_engine::Trade {
            agg_id: *id,
            timestamp_ms: 1_700_000_000_000 + *id as i64 * 100,
            price: rust_decimal::Decimal::from_str_exact(price).unwrap(),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        };
        app.active_tab_mut()
            .ingest_live_trade_at(&trade, trade.timestamp_ms);
    }
    fn bar(app: &mut QuantickApp, id: &mut u64, open: &str, close: &str) {
        for _ in 0..49 {
            print(app, id, open);
        }
        print(app, id, close);
    }

    let (mut app, _events, _commands, _book) = test_app();
    let rectangle = drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .expect("the rectangle tool is registered");
    {
        let pane = &mut app.active_tab_mut().flow_pane;
        pane.drawings
            .place(rectangle, drawings::ChartPoint::at(0.0, 105.0));
        pane.drawings
            .place(rectangle, drawings::ChartPoint::at(30.0, 115.0));
    }
    let drawing = app.active_tab().flow_pane.drawings.items()[0].id;
    let mut form =
        crate::strategy_presets::StoredPreset::starting_point(quantick_engine::Side::Sell);
    form.window = 3;
    form.min_range = "0".to_owned();
    form.on_break = "retest_limit".to_owned();
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            pane::PaneSide::Flow,
            drawing,
            &form,
            "BF retest".to_owned(),
        )
        .expect("the retest form compiles");

    let mut id = 0u64;
    bar(&mut app, &mut id, "110", "109");
    bar(&mut app, &mut id, "109", "108");
    // Body 4 over average (1+1+4)/3 = 2: force, closing below the 105
    // edge. The bar's range is 4 (prints at 108 and 104): TP 100.
    bar(&mut app, &mut id, "108", "104");
    {
        let tab = app.active_tab();
        assert_eq!(
            tab.paper.working_orders().len(),
            1,
            "the retest limit rests at the cut edge"
        );
        let instance = tab
            .anchors_on(crate::pane::PaneSide::Flow)
            .for_drawing(drawing)
            .expect("instance");
        assert!(
            matches!(
                instance.armed.state(),
                quantick_strategy::ArmedState::Fired { retest: true, .. }
            ),
            "the instance narrates a resting retest, got {:?}",
            instance.armed.state()
        );
    }

    // The tape walks straight down through the projected target (100):
    // the order removes itself — no fill, no trade — and the one-shot
    // instance stops with the reason on the badge.
    print(&mut app, &mut id, "100");
    let tab = app.active_tab();
    assert!(
        tab.paper.working_orders().is_empty(),
        "the target print removed the resting limit"
    );
    assert!(tab.paper.is_flat(), "no trade happened");
    let instance = tab
        .anchors_on(crate::pane::PaneSide::Flow)
        .for_drawing(drawing)
        .expect("instance");
    assert_eq!(
        instance.armed.state(),
        &quantick_strategy::ArmedState::Disarmed {
            reason: quantick_strategy::DisarmReason::TargetBeforeRetest
        }
    );
    assert_eq!(instance.armed.status_line(), "target hit before retest");
}

/// The two panes open different menus, so the scripted right-click has to
/// name one — and refuse anything it does not recognise, since opening the
/// wrong pane's menu photographs a defect that is not there.
#[test]
fn the_context_menu_hook_names_a_pane_or_opens_nothing() {
    assert_eq!(
        ContextMenuPane::from_env_value("tape"),
        Some(ContextMenuPane::Tape)
    );
    assert_eq!(
        ContextMenuPane::from_env_value(" LANE "),
        Some(ContextMenuPane::Tape)
    );
    assert_eq!(
        ContextMenuPane::from_env_value("chart"),
        Some(ContextMenuPane::Chart)
    );
    assert_eq!(
        ContextMenuPane::from_env_value("candles"),
        Some(ContextMenuPane::Chart)
    );
    for refused in ["", "1", "true", "both", "pane"] {
        assert_eq!(ContextMenuPane::from_env_value(refused), None, "{refused}");
    }
}

/// The gesture the trader asked for: drag the properties popup somewhere
/// useful, take the hand off it, and the cockpit has kept it — with no trip
/// through the Workspace menu, because nobody arranging a chart mid-session
/// stops to save a layout.
///
/// And *only* that: the second half of this test is the important one. A
/// drag must not quietly adopt whatever the tab strip happens to hold as
/// the startup screen — a trader who opens a tab to check something, then
/// nudges the popup, must not find that tab waiting for them tomorrow.
#[test]
fn parking_the_properties_popup_autosaves_it_to_the_workspace() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    with_a_saved_workspace(&mut app, &ctx, "popup-parked");
    let tabs_when_saved = ui_state::load(app.runtime.workspace.ui_state_path()).tabs;
    // Drift away from the saved cockpit, the way a session does — a bar
    // rule, which is recorded per tab, so a full capture would show here.
    app.active_tab_mut().flow_pane.set_spec(BarSpec::Tick(500));
    run_frame(&mut app, &ctx);
    draw_horizontal_line(&mut app, &ctx, 300.0);

    let parked = park_the_popup(&mut app, &ctx, egui::vec2(150.0, 90.0));

    let file = ui_state::load(app.runtime.workspace.ui_state_path());
    assert_eq!(
        file.chrome
            .expect("the chrome is still there")
            .inspector_position,
        Some([parked.x, parked.y]),
        "the file holds the position the hand came off at"
    );
    assert_eq!(
        file.tabs, tabs_when_saved,
        "and nothing else — the drift is not adopted as the startup screen"
    );
    assert!(
        !app.surfaces
            .toast
            .model_state
            .message()
            .is_some_and(|message| message.contains("Workspace saved")),
        "an autosave nobody asked for by name does not talk over the trader"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// A workspace with no chrome section is left alone rather than grown one.
/// That is what a `Reset startup layout` leaves behind, and recreating the
/// file from a popup drag would undo the reset the trader just asked for.
#[test]
fn parking_the_popup_never_recreates_a_workspace_that_was_reset() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("popup-after-reset"));
    run_frame(&mut app, &ctx);
    draw_horizontal_line(&mut app, &ctx, 300.0);

    park_the_popup(&mut app, &ctx, egui::vec2(150.0, 90.0));

    assert!(
        !app.runtime.workspace.ui_state_path().exists(),
        "no startup workspace is conjured out of a window drag"
    );
}

#[test]
fn a_default_preset_shapes_new_fibs_and_leaves_existing_ones_alone() {
    use crate::drawings::DrawingPayload as _;
    use quantick_drawings::FibPayload;

    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);

    // First fib: the built-in standard start.
    arm_drawing_from_toolbox(&mut app, &ctx, "fib-retracement");
    drag_chart(
        &mut app,
        &ctx,
        egui::pos2(600.0, 250.0),
        egui::pos2(900.0, 400.0),
    );
    let standard_levels = app.active_tab().flow_pane.drawings.items()[0]
        .payload
        .as_any()
        .downcast_ref::<FibPayload>()
        .expect("fib payload")
        .levels
        .len();
    assert_eq!(standard_levels, 7);

    // Save a compact custom preset and make it the default for new fibs.
    let presets = crate::scratch::ScratchFile::new("default-preset-test", "presets.toml");
    let mut store = drawings::presets::PresetStore::load_from(presets.path().to_path_buf());
    let mut compact = FibPayload::new(quantick_drawings::FibKind::Retracement);
    compact.apply_preset(&quantick_drawings::RETRACEMENT_PRESETS[1]);
    let exported = compact.export_preset().expect("fib exports presets");
    assert!(store.save_custom_preset("fib-retracement", "mine", exported, false));
    store.set_default_preset("fib-retracement", Some("mine".into()));
    let preset_path = store.path().to_path_buf();
    app.drawings.presets = store;

    // Second fib starts from the default preset. Drawn clear of the
    // inspector the first fib opened (x >= 410): the panel is opaque to
    // the pointer, so a press behind it drops no anchor.
    arm_drawing_from_toolbox(&mut app, &ctx, "fib-retracement");
    drag_chart(
        &mut app,
        &ctx,
        egui::pos2(500.0, 250.0),
        egui::pos2(650.0, 400.0),
    );
    let new_levels = app.active_tab().flow_pane.drawings.items()[1]
        .payload
        .as_any()
        .downcast_ref::<FibPayload>()
        .expect("fib payload")
        .levels
        .len();
    assert_eq!(new_levels, 5, "a new fib starts from the default preset");

    // ...and the first one is untouched.
    let old_levels = app.active_tab().flow_pane.drawings.items()[0]
        .payload
        .as_any()
        .downcast_ref::<FibPayload>()
        .expect("fib payload")
        .levels
        .len();
    assert_eq!(old_levels, 7, "the default never rewrites existing objects");
    let _ = std::fs::remove_file(preset_path);
}

#[test]
fn switching_to_a_feed_with_a_declared_preset_applies_it_then() {
    // Feed "binance" declares nothing; a second feed declares the pie
    // look. Opening on the first must not apply it — moving to the
    // second must.
    let mut config = test_config();
    config.feeds.push(FeedConfig {
        id: "mt".to_string(),
        name: "MetaTrader 5".to_string(),
        provider: ProviderKind::MetaTrader,
        symbols: vec!["WINQ26".to_string()],
        bubble_preset: Some("live lane pie".to_string()),
        symbol_bubble_presets: Default::default(),
        asset_families: Vec::new(),
        asset_aliases: Default::default(),
        symbol_asset_modes: Default::default(),
        symbol_widgets: Default::default(),
        symbol_costs: Default::default(),
        symbol_icons: Default::default(),
        contract_rolls: Default::default(),
        default_layout: None,
        default_bars: None,
        record_deals: false,
        short_name: None,
        sync: Default::default(),
        idle_timeout_secs: 30,
    });
    let mut app = app_on(config, "binance", "TESTUSDT");
    let opened_with = app.active_tab().tape().active_preset_for_test().to_string();
    assert_ne!(
        opened_with, "live lane pie",
        "nothing declared, nothing applied"
    );

    // The switch path runs this after installing the new feed handle.
    app.active_tab_mut().feed_id = "mt".to_string();
    app.active_tab_mut().symbol = "WINQ26".to_string();
    with_config(&mut app, |tab, config| {
        tab.apply_asset_bubbles_after_switch(config)
    });
    assert_eq!(
        app.active_tab().tape().active_preset_for_test(),
        "live lane pie"
    );
}

#[test]
fn a_symbol_hop_onto_a_symbol_declared_preset_applies_it() {
    // The feed declares the pie look; one of its symbols reads
    // differently and says so. Hopping onto that symbol applies its
    // look; hopping back applies the feed-wide one again, because the
    // resolved declarations differ in both directions.
    let mut config = test_config();
    config.feeds[0].bubble_preset = Some("live lane pie".to_string());
    config.feeds[0]
        .symbol_bubble_presets
        .insert("ETHUSDT".to_string(), "dense tape".to_string());
    let mut app = app_on(config, "binance", "TESTUSDT");
    assert_eq!(
        app.active_tab().tape().active_preset_for_test(),
        "live lane pie"
    );

    app.active_tab_mut().symbol = "ETHUSDT".to_string();
    with_config(&mut app, |tab, config| {
        tab.apply_asset_bubbles_after_switch(config)
    });
    assert_eq!(
        app.active_tab().tape().active_preset_for_test(),
        "dense tape"
    );

    app.active_tab_mut().symbol = "TESTUSDT".to_string();
    with_config(&mut app, |tab, config| {
        tab.apply_asset_bubbles_after_switch(config)
    });
    assert_eq!(
        app.active_tab().tape().active_preset_for_test(),
        "live lane pie"
    );
}

#[test]
fn grouping_restart_commits_only_after_command_is_queued() {
    let (mut app, _evt_tx, mut cmd_rx, _book_tx) = test_app();
    enable_heatmap_with_snapshot(&mut app, &mut cmd_rx);
    let grouping = Decimal::new(5, 2);

    assert!(
        app.active_tab_mut()
            .tape_mut()
            .stage_capture_grouping_for_test(grouping)
    );
    assert_eq!(app.active_tab_mut().tape_mut().health().active_levels, 2);
    app.active_tab_mut().restart_book_capture();

    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(FeedCommand::RestartBookCapture { .. })
    ));
    assert_eq!(
        app.active_tab_mut()
            .tape_mut()
            .base_capture_grouping_for_test(),
        grouping
    );
    assert_eq!(app.active_tab_mut().tape_mut().health().active_levels, 0);
    assert_eq!(
        app.active_tab_mut().tape_mut().health().status,
        "connecting"
    );
}

/// And restoring it puts the window back. The pair is the whole feature:
/// a capture nothing can reopen is a file, not a workspace.
#[test]
fn a_restored_workspace_puts_the_window_back() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.arrangement_adapter()
        .restore_workspace(ui_state::Workspace::new(
            true,
            None,
            0,
            vec![ui_state::SavedTab {
                split_fraction: Some(0.4),
                focus: Some(ui_state::SavedFocus::Flow),
                time_bars: Some("time:5m".to_owned()),
                ..ui_state::SavedTab::new(
                    "binance",
                    "TESTUSDT",
                    crate::config::DeclaredLayout::TimeAndFlow,
                    "dollar:250000",
                )
            }],
            Some(ui_state::SavedChrome {
                timezone_minutes: 330,
                dock_visible: false,
                dock_tab: Some(ui_state::SavedDockTab::Trades),
                rail_visible: false,
                rail_dock: ui_state::SavedRailDock::Bottom,
                perf_readings: false,
                legacy_favorite_tools: Vec::new(),
                progressive_history: false,
                history_reach: None,
                history_reach_span_minutes: None,
                venue_lead_in: false,
                record_deals: None,
                inspector_position: Some([260.0, 480.0]),
                orderflow_folds: Default::default(),
            }),
        ));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let tab = app.active_tab();
    assert_eq!(tab.canvas.layout, CanvasLayout::TimeAndFlow);
    assert!((tab.canvas.split_fraction - 0.4).abs() < f32::EPSILON);
    assert_eq!(
        tab.focused_side(),
        PaneSide::Flow,
        "the saved focus wins over the pane the layout switch revealed"
    );
    assert_eq!(
        tab.flow_pane.series.state.spec(),
        &BarSpec::Dollar(rust_decimal::Decimal::from(250_000)),
        "the flow pane opens on the rule the workspace recorded"
    );
    assert_eq!(
        tab.time_pane().map(|pane| *pane.series.state.spec()),
        Some(BarSpec::Time(300_000).into()),
        "and the time pane on its saved interval, not the header default"
    );
    assert_eq!(app.runtime.tz.minutes(), 330);
    assert!(
        !app.surfaces.dock.visible(),
        "a dock the trader hid stays hidden, tab remembered underneath"
    );
    assert_eq!(app.surfaces.dock.tab(), Some(DockTab::Trades));
    assert!(!app.surfaces.toolrail.visible());
    assert_eq!(app.surfaces.toolrail.dock(), ToolboxDock::Bottom);
    assert!(!app.health.show_perf);
    assert!(
        !app.runtime.history.progressive_history,
        "a trader who chose the single-request fetch reopens on it"
    );
    assert!(
        app.runtime
            .tabs
            .iter()
            .all(|tab| !tab.session.progressive_history()),
        "and every tab phrases its request that way"
    );
    assert_eq!(
        app.surfaces.drawing_chrome.inspector_pos(),
        Some(egui::pos2(260.0, 480.0)),
        "the properties popup reopens where the trader parked it"
    );
    assert!(
        app.surfaces.drawing_chrome.inspector_moved(),
        "and counts as hand-placed, so automatic placement does not undo it"
    );
}

/// A stop filling on a chart the trader is not looking at is exactly the
/// news they most need, and the old per-tab toast dropped it silently —
/// it was drawn for the active tab only, on a clock that started when the
/// message was raised, so by the time the tab was looked at the toast had
/// already expired. It travels now, and it says which market it is about:
/// an unlabelled "SIM: dropped at the fill" would read as being about the
/// chart on screen.
#[test]
fn a_background_tabs_acknowledgement_travels_and_names_its_market() {
    let (mut app, _commands) = app_with_history(50);
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    assert!(app.runtime.tabs.len() >= 2, "a second market is open");
    let watched = app.runtime.tabs.active_index();
    let background = app
        .runtime
        .tabs
        .iter()
        .position(|tab| tab.symbol != app.runtime.tabs[watched].symbol)
        .expect("the two tabs are on different markets");
    let symbol = app.runtime.tabs[background].symbol.clone();

    app.runtime
        .tabs
        .runtime_mut(background)
        .paper
        .show_toast("SIM: stop filled".to_owned());
    frame_tail::settle_paper_panels(
        &mut app.runtime.tabs,
        &mut app.surfaces.toast,
        Instant::now(),
    );

    let toast = app
        .surfaces
        .toast
        .model_state
        .message()
        .expect("a background tab is still heard");
    assert!(
        toast.starts_with(&format!("{symbol} · ")),
        "it names the market it is about, in the window's own separator, got '{toast}'"
    );
    assert!(
        toast.contains("stop filled"),
        "and still says what happened"
    );
}

/// Saving says so. A trader who arranges a cockpit and clicks Save has no
/// other way to tell it worked than restarting — and it says so through
/// the acknowledgement channel the window already has, rather than by
/// pushing a cell onto the status line and sliding the readings sideways
/// for eight seconds.
#[test]
fn saving_the_workspace_acknowledges_itself() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("notice"));
    assert!(app.surfaces.toast.model_state.message().is_none());

    app.workspace_save_adapter().save_workspace("test");

    let toast = app
        .surfaces
        .toast
        .model_state
        .message()
        .expect("the save reports itself");
    assert!(
        toast.contains("saved"),
        "the answer has to say what happened, got '{toast}'"
    );
    assert!(
        !app.surfaces.toast.model_state.offers_undo(),
        "the file it replaced is gone; an Undo button here would lie"
    );
    assert!(
        app.runtime.workspace.ui_state_path().exists(),
        "and the file it claims to have written is on disk"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// Saving the startup screen must not throw the bookmarks away: every
/// write rewrites the whole file.
#[test]
fn saving_the_startup_screen_keeps_the_bookmarks() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("bookmarks-survive"));
    let bookmark = seeded_bookmark(&app, "scalp");
    app.runtime.workspace.session_mut().keep_bookmark(bookmark);

    app.workspace_save_adapter().save_workspace("test");

    assert!(
        ui_state::load(app.runtime.workspace.ui_state_path())
            .named("scalp")
            .is_some(),
        "a bookmark cannot be collateral damage of saving the startup screen"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// The reason the user asked for named workspaces: a way back after a
/// reset. Reset deleting the bookmarks would break the feature at exactly
/// the moment it exists for.
#[test]
fn resetting_the_startup_layout_keeps_the_bookmarks() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("reset-keeps"));
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let bookmark = seeded_bookmark(&app, "before the mess");
    app.runtime.workspace.session_mut().keep_bookmark(bookmark);
    app.workspace_save_adapter().save_workspace("test");

    app.workspace_save_adapter().forget_workspace();

    let file = ui_state::load(app.runtime.workspace.ui_state_path());
    assert!(
        file.tabs.is_empty(),
        "the startup arrangement is what Reset clears"
    );
    assert!(
        file.named("before the mess").is_some(),
        "the way back survives the reset it exists for"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// With nothing named, Reset still removes the file outright.
#[test]
fn resetting_with_no_bookmarks_removes_the_file() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("reset-removes"));
    app.workspace_save_adapter().save_workspace("test");
    assert!(app.runtime.workspace.ui_state_path().exists());

    app.workspace_save_adapter().forget_workspace();

    assert!(!app.runtime.workspace.ui_state_path().exists());
}

/// The automatic tier: a trader who never opens the Workspace menu still
/// reopens where they left off. Without this the feature is only the
/// explicit half, and the half most people would never find.
#[test]
fn closing_the_window_keeps_the_arrangement_when_autosave_is_on() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("exit-save"));
    app.runtime.workspace.session_mut().set_save_on_exit(true);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    run_frame(&mut app, &ctx);

    close_requested_frame(&mut app, &ctx);

    let saved = ui_state::load(app.runtime.workspace.ui_state_path());
    assert_eq!(
        saved.tabs.first().map(|tab| tab.layout),
        Some(crate::config::DeclaredLayout::TimeAndFlow),
        "the window that closed is the window that reopens"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// And switching it off means exactly that: the trader who curates their
/// startup layout by hand must not have it overwritten by whatever their
/// last session drifted into.
#[test]
fn closing_the_window_writes_nothing_when_autosave_is_off() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("exit-no-save"));
    app.runtime.workspace.session_mut().set_save_on_exit(false);
    run_frame(&mut app, &ctx);

    close_requested_frame(&mut app, &ctx);

    assert!(
        !app.runtime.workspace.ui_state_path().exists(),
        "autosave off must leave the saved workspace untouched"
    );
}

/// Autosave is a property of the file it governs, so switching it has to
/// reach the disk on the spot — waiting for the exit would mean waiting
/// for the exit it may have just switched off.
#[test]
fn switching_autosave_off_is_itself_saved() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("autosave"));
    app.runtime.workspace.session_mut().set_save_on_exit(false);
    app.workspace_save_adapter()
        .save_workspace("save_on_exit_toggled");

    assert!(
        !ui_state::load(app.runtime.workspace.ui_state_path()).save_on_exit,
        "a trader who switched autosave off must not find it back on"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// A file this build cannot read is not this build's to rewrite.
///
/// Writing a standing choice reads the file, swaps one field and writes it
/// back. Reading through the startup loader would hand back the *defaults*
/// for a workspace from a newer build or one a bad shutdown truncated — so
/// a single star click would replace the trader's tabs, bookmarks and
/// replay folder with an empty file, and would do it with autosave off.
#[test]
fn a_workspace_this_build_cannot_read_survives_a_star() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("star-unreadable"));
    // A workspace from a version this build does not know.
    let from_tomorrow = "version = 99\nsaved = []\nkeep_me = true\n";
    std::fs::write(app.runtime.workspace.ui_state_path(), from_tomorrow).unwrap();

    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    assert_eq!(
        std::fs::read_to_string(app.runtime.workspace.ui_state_path()).expect("still there"),
        from_tomorrow,
        "a file this build cannot parse is left byte for byte alone"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// Picking a replay folder must not switch autosave back on.
///
/// Every standing choice goes through one read-swap-write now, which is
/// what makes this impossible: the folder pick used to skip carrying
/// `save_on_exit`, so on an installation with no file yet it wrote the
/// default — `true` — over a switch the trader had turned off.
#[test]
fn picking_a_replay_folder_does_not_switch_autosave_back_on() {
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .set_ui_state_path(scratch_ui_state("folder-autosave"));
    app.runtime.workspace.session_mut().set_save_on_exit(false);

    app.workspace_save_adapter()
        .write_replay_folder(Some("D:/tape"));

    let file = ui_state::load(app.runtime.workspace.ui_state_path());
    assert_eq!(file.replay_folder.as_deref(), Some("D:/tape"));
    assert!(
        !file.save_on_exit,
        "a folder pick is not a request to switch autosave on"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.ui_state_path());
}

/// The layouts are one shared library, whatever each pane is showing:
/// renaming one renames it on every pane that shows it — and on the strip
/// every pane reads — while a pane on another layout keeps its own name.
///
/// The trader's way of putting it: rename `Layout 1` and it is renamed in
/// every window. The name lives in the book; a pane carries a copy only
/// for its own header, and this is what keeps that copy from becoming a
/// second source of truth.
#[test]
fn renaming_a_layout_renames_it_on_every_pane_that_shows_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = split_app(&ctx, 200);
    let first = app.runtime.layout_state().layouts().active_id();
    assert_eq!(
        app.runtime
            .layout_state()
            .pane_layout(app.runtime.tabs.active_id(), PaneSide::Time(0)),
        first,
        "both panes open on the one layout there is"
    );

    assert_eq!(
        app.layout_adapter().rename_layout(first, "opening"),
        Ok(true)
    );
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        assert_eq!(
            app.active_tab().pane(side).layout.label,
            "opening",
            "the rename reached {side:?}"
        );
    }

    // Put the context pane on a second layout, and rename that one.
    let point = pane_point(&app, PaneSide::Time(0));
    click_chart(&mut app, &ctx, point);
    let second = app
        .layout_adapter()
        .create_layout(Some("levels"))
        .expect("second");
    assert_eq!(
        app.layout_adapter()
            .rename_layout(second, "levels revisited"),
        Ok(true)
    );
    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).layout.label,
        "levels revisited"
    );
    assert_eq!(
        app.active_tab().flow_pane.layout.label,
        "opening",
        "the pane on the other layout kept its own name"
    );

    // The strip both panes read lists both layouts, under the new names.
    let names: Vec<&str> = app
        .runtime
        .layout_state()
        .layouts()
        .layouts()
        .iter()
        .map(|layout| layout.name.as_str())
        .collect();
    assert_eq!(names, vec!["opening", "levels revisited"]);
}

/// A bookmark the session holds, as one read from an older build's file would be.
fn seeded_bookmark(app: &QuantickApp, name: &str) -> ui_state::NamedArrangement {
    let saved = app.workspace_state().capture_workspace();
    ui_state::NamedArrangement {
        name: name.to_owned(),
        window: None,
        active_tab: saved.active_tab,
        tabs: saved.tabs,
        chrome: None,
    }
}

#[test]
fn an_idle_save_adapter_allocates_nothing() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        let before = crate::work_meter::tally();
        for _ in 0..1000 {
            app.workspace_save_adapter().maintain_workspace(ctx);
        }
        let work = crate::work_meter::tally().since(before);
        assert_eq!(work.allocs, 0);
        assert_eq!(work.alloc_bytes, 0);
        assert_eq!(work.reallocs, 0);
        assert_eq!(work.realloc_copy_bytes, 0);
    });
    assert!(!app.runtime.workspace.ui_state_path().exists());
}

#[test]
fn the_day_before_alone_does_not_keep_a_reset_file() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.surfaces.toolrail.set_favorites(&[]);
    app.workspace_save_adapter().write_replay_day_before(true);
    assert!(app.runtime.workspace.session().saved());
    assert_eq!(
        ui_state::load(app.runtime.workspace.ui_state_path()).replay_day_before,
        Some(true)
    );
    app.workspace_save_adapter().forget_workspace();
    assert!(!app.runtime.workspace.ui_state_path().exists());
    assert!(!app.runtime.workspace.session().saved());
}

#[test]
fn an_idle_or_pending_picker_allocates_nothing() {
    let (mut app, _evt, _cmd, _book) = test_app();
    for pending in [false, true] {
        let (_sender, receiver) = std::sync::mpsc::channel();
        if pending {
            app.runtime
                .workspace
                .picker_mut()
                .set_pending_for_test(WorkspacePick::Import, receiver);
        }
        let before = crate::work_meter::tally();
        for _ in 0..1000 {
            app.workspace_bundle_adapter().poll_picker();
            if pending {
                app.runtime.workspace.picker_mut().open_import();
                let tab = &app.runtime.tabs[app.runtime.tabs.active_index()];
                app.runtime
                    .workspace
                    .picker_mut()
                    .open_export(&tab.symbol, tab.flow_pane.series.state.spec());
            }
        }
        let work = crate::work_meter::tally().since(before);
        assert_eq!(work.allocs, 0);
        assert_eq!(work.alloc_bytes, 0);
        assert_eq!(work.reallocs, 0);
        assert_eq!(work.realloc_copy_bytes, 0);
        assert_eq!(app.runtime.workspace.picker_open(), pending);
        assert_eq!(app.surfaces.toast.model_state.message(), None);
        assert!(app.runtime.workspace.session().recent().is_empty());
        assert!(!app.runtime.workspace.ui_state_path().exists());
    }
}

#[test]
fn a_lost_picker_clears_and_reports_once() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let (sender, receiver) = std::sync::mpsc::channel();
    app.runtime
        .workspace
        .picker_mut()
        .set_pending_for_test(WorkspacePick::Import, receiver);
    drop(sender);
    app.workspace_bundle_adapter().poll_picker();
    assert!(!app.runtime.workspace.picker_open());
    assert_eq!(
        app.surfaces.toast.model_state.message(),
        Some("The file chooser could not open — see the log. Try again.")
    );
    app.surfaces.toast.model_state = Default::default();
    app.workspace_bundle_adapter().poll_picker();
    assert_eq!(app.surfaces.toast.model_state.message(), None);
}

#[test]
fn a_chosen_export_writes_and_visits() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let output = crate::scratch::ScratchFile::new("bundle-picker-export", "chosen.qws.toml");
    let (sender, receiver) = std::sync::mpsc::channel();
    app.runtime
        .workspace
        .picker_mut()
        .set_pending_for_test(WorkspacePick::Export, receiver);
    sender.send(Some(output.to_path_buf())).unwrap();
    app.workspace_bundle_adapter().poll_picker();
    assert!(!app.runtime.workspace.picker_open());
    assert!(output.is_file());
    assert_eq!(
        app.runtime.workspace.session().recent(),
        [output.to_string_lossy().into_owned()]
    );
    assert_eq!(
        app.runtime.workspace.recent_on_disk(),
        [output.to_path_buf()]
    );
    assert!(
        app.surfaces
            .toast
            .model_state
            .message()
            .unwrap()
            .starts_with("Workspace exported to ")
    );
}

#[test]
fn a_failed_export_does_not_visit() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let output = crate::scratch::ScratchDir::new("bundle-export-directory");
    app.workspace_bundle_adapter().export_workspace_to(&output);
    assert!(app.runtime.workspace.session().recent().is_empty());
    assert!(app.runtime.workspace.recent_on_disk().is_empty());
    assert!(output.is_dir());
    assert!(
        app.surfaces
            .toast
            .model_state
            .message()
            .unwrap()
            .starts_with("Workspace not exported — ")
    );
}

#[test]
fn an_import_reloads_a_store_absent_from_the_bundle() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.added_symbols.add("binance", "KEPTUSDT");
    symbols_file::save(app.runtime.workspace.symbols_path(), &app.added_symbols).unwrap();
    app.added_symbols.remove("binance", "KEPTUSDT");
    let input = crate::scratch::ScratchFile::new("bundle-absent-store", "empty.qws.toml");
    std::fs::write(&input, "version = 1\nname = 'empty'\n[sections]\n").unwrap();
    app.workspace_bundle_adapter().import_workspace_from(&input);
    assert!(app.added_symbols.contains("binance", "KEPTUSDT"));
    assert_eq!(
        app.runtime.workspace.session().recent(),
        [input.to_string_lossy().into_owned()]
    );
    assert!(
        app.surfaces
            .toast
            .model_state
            .message()
            .unwrap()
            .contains("0 settings groups restored")
    );
}
