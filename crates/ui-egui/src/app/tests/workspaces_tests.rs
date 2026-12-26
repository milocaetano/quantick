use super::bare_canvas::bare_app_with_history;
use super::minimised_tests::hidden_tick;
use super::*;
use crate::panel_test_support::TestPass as _;
use quantick_engine::bar_registry::definitions::{TICK, TIME};
use quantick_shell_runtime::workspace_picker::WorkspacePick;
/// The whole point of the feature, end to end inside a running app:
/// export a cockpit, change it, open the file back, and the cockpit the
/// trader saved is the cockpit on screen.
///
/// Under test every store resolves to a per-process scratch home
/// (`quantick_stores::home::test_path`), so this touches no real documents folder.
#[test]
fn a_cockpit_exported_from_the_app_comes_back_when_it_is_opened() {
    let (mut app, _evt, _cmd, _book) = test_app();
    // A cockpit worth keeping: a layer off, a symbol added, a rail
    // favourite — three different stores.
    app.added_symbols.add("binance", "WINQ26");
    symbols_file::save(
        app.runtime.workspace.files.symbols_path(),
        &app.added_symbols,
    )
    .expect("symbols written");
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    app.commit_desk(DeskWrite::Save("test"));

    let file = crate::scratch::ScratchFile::new("app-bundle", "workspace.qws.toml");
    app.workspace_bundle_adapter().export_workspace_to(&file);
    assert!(file.is_file(), "the export reached the disk");
    assert_eq!(
        app.runtime.workspace.files.session().recent().len(),
        1,
        "and the file joined the Open-recent menu"
    );

    // Now undo all of it, the way a trader rearranging their screen would.
    app.added_symbols.remove("binance", "WINQ26");
    symbols_file::save(
        app.runtime.workspace.files.symbols_path(),
        &app.added_symbols,
    )
    .expect("symbols written");
    app.surfaces.toolrail.set_favorites(&[]);
    app.commit_desk(DeskWrite::Save("test"));
    assert!(!app.added_symbols.contains("binance", "WINQ26"));

    app.workspace_bundle_adapter().import_workspace_from(&file);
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

#[test]
fn saved_workspace_restores_both_right_and_vertical_rails() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = bare_app_with_history(50);
    app.runtime
        .workspace
        .files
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
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({"upper_pane_id": upper.to_string(), "lower_pane_id": lower.to_string(), "fraction": "0"}),
    ).unwrap();
    assert!(app.active_tab_mut().canvas.fold(true, true));
    run_frame(&mut app, &ctx);
    app.commit_desk(DeskWrite::Save("test"));
    let saved = ui_state::load(app.runtime.workspace.files.ui_state_path());
    assert!(saved.tabs[0].flow_collapsed);
    assert_eq!(saved.tabs[0].context_panes_collapsed, vec![true, false]);
    let config = app.config.clone();
    app.restore_workspace(ui_state::restore(
        saved,
        &config,
        crate::pane::clamp_pane_fraction,
    ));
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

/// One browser pass settles its action first, then the folder, then the
/// day-before tick, and both choices are on disk beside each other.
#[test]
fn a_replay_pass_opens_then_saves_the_folder_then_the_day_before_tick() {
    use super::control_hook_wiring_tests::RecordedEvents;
    use tracing_subscriber::prelude::*;
    const ORDER: [&str; 3] = [
        "REPLAY_OPENED",
        "REPLAY_FOLDER_REMEMBERED",
        "REPLAY_DAY_BEFORE_REMEMBERED",
    ];
    let (mut app, _evt, _cmd, _book) = test_app();
    let path = scratch_ui_state("replay-choices");
    app.runtime.workspace.files.set_ui_state_path(path.clone());
    let asked = quantick_ui_model::replay_browser::Effects {
        folder_change: Some(Some("D:/tape".to_owned())),
        day_before_change: Some(false),
        ..Default::default()
    };
    let session = quantick_replay::Session::from_text(
        std::path::Path::new("WINJ26_2026-03-16.csv"),
        "# quantick,csv,1\n# symbol=WINJ26\n# timezone=-03:00\n\
         Date,Time,Price,Volume,Side\n2026-03-16,10:01:08.000,182035,12,B\n",
        quantick_replay::ParseOptions::default(),
    )
    .expect("fixture session parses");
    let open = crate::replay_view::ReplayAction::Open(Box::new(quantick_feed::ReplayRequest {
        session: std::sync::Arc::new(session),
        options: quantick_feed::ReplayOptions::default(),
    }));
    let recorded = RecordedEvents::default();
    let subscriber = tracing_subscriber::registry().with(recorded.clone());
    tracing::subscriber::with_default(subscriber, || {
        frame_calls::settle_replay_browser(&mut app, (Some(open), asked));
    });
    assert_eq!(recorded.order_of(&ORDER), ORDER);
    let file = ui_state::load(&path);
    assert_eq!(file.replay_folder.as_deref(), Some("D:/tape"));
    assert_eq!(file.replay_day_before, Some(false));
    let _ = std::fs::remove_file(path);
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
    let mut h = canvas_harness();
    with_a_saved_workspace(&mut h, "popup-parked");
    let tabs_when_saved = ui_state::load(h.state().runtime.workspace.files.ui_state_path()).tabs;
    // Drift away from the saved cockpit, the way a session does — a bar
    // rule, which is recorded per tab, so a full capture would show here.
    (h.state_mut().active_tab_mut().flow_pane).set_spec(TICK.of(500));
    h.step();
    place_drawing(&mut h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);

    let parked = park_the_popup(&mut h, egui::vec2(150.0, 90.0));

    let file = ui_state::load(h.state().runtime.workspace.files.ui_state_path());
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
        !(h.state().surfaces.toast.model_state.message())
            .is_some_and(|message| message.contains("Workspace saved")),
        "an autosave nobody asked for by name does not talk over the trader"
    );
    let _ = std::fs::remove_file(h.state().runtime.workspace.files.ui_state_path());
}

/// A workspace with no chrome section is left alone rather than grown one.
/// That is what a `Reset startup layout` leaves behind, and recreating the
/// file from a popup drag would undo the reset the trader just asked for.
#[test]
fn parking_the_popup_never_recreates_a_workspace_that_was_reset() {
    let (mut app, _commands) = bare_app_with_history(200);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("popup-after-reset"));
    let mut h = app_harness(app, TEST_WINDOW);
    place_drawing(&mut h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);

    park_the_popup(&mut h, egui::vec2(150.0, 90.0));

    assert!(
        !h.state().runtime.workspace.files.ui_state_path().exists(),
        "no startup workspace is conjured out of a window drag"
    );
}

/// And restoring it puts the window back. The pair is the whole feature:
/// a capture nothing can reopen is a file, not a workspace. What the restore
/// itself does is shell-runtime's `workspace_restore_tests`; this needs real
/// frames, which build the time pane a frame after the restore, and the
/// window's own dock, rail and popup.
#[test]
fn a_restored_workspace_puts_the_window_back() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = bare_app_with_history(50);
    app.restore_workspace(Workspace::new(
        true,
        None,
        0,
        vec![SavedTab {
            split_fraction: Some(0.4),
            focus: Some(SavedFocus::Flow),
            time_bars: Some("time:5m".to_owned()),
            ..SavedTab::new(
                "binance",
                "TESTUSDT",
                quantick_stores::config::DeclaredLayout::TimeAndFlow,
                "dollar:250000",
            )
        }],
        Some(SavedChrome {
            dock_tab: Some(SavedDockTab::Trades),
            progressive_history: false,
            inspector_position: Some([260.0, 480.0]),
            ..SavedChrome::new(330, false, false, SavedRailDock::Bottom, false)
        }),
    ));
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    let tab = app.active_tab();
    assert_eq!(
        tab.time_pane().map(|pane| *pane.series.state.spec()),
        Some(TIME.of(300_000)),
        "and the time pane on its saved interval, not the header default"
    );
    assert!(
        !app.surfaces.dock.visible(),
        "a dock the trader hid stays hidden, tab remembered underneath"
    );
    assert_eq!(app.surfaces.dock.tab(), Some(DockTab::Trades));
    assert!(!app.surfaces.toolrail.visible());
    assert_eq!(app.surfaces.toolrail.dock(), ToolboxDock::Bottom);
    let perf = quantick_control_wire::settings_sections::SettingSwitch::PerfReadings;
    assert!(!app.runtime.switches.on(perf));
    assert!(
        !app.runtime.history.progressive_history,
        "a trader who chose the single-request fetch reopens on it"
    );
    assert!(
        app.runtime
            .tabs
            .iter()
            .all(|tab| !tab.core.session.progressive_history()),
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

/// A trader who never opens the Workspace menu still reopens where they left
/// off. A minimised window closes from the taskbar with nothing painted.
#[test]
fn closing_the_window_keeps_the_arrangement_when_autosave_is_on() {
    for minimised in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _commands) = bare_app_with_history(50);
        let files = &mut app.runtime.workspace.files;
        files.set_ui_state_path(scratch_ui_state("exit-save"));
        files.session_mut().set_save_on_exit(true);
        app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
        run_frame(&mut app, &ctx);
        if minimised {
            let commands = hidden_tick(&mut app, &ctx, true);
            assert!(!commands.contains(&egui::ViewportCommand::CancelClose));
        } else {
            close_requested_frame(&mut app, &ctx);
        }
        let saved = ui_state::load(app.runtime.workspace.files.ui_state_path());
        assert_eq!(
            saved.tabs.first().map(|tab| tab.layout),
            Some(quantick_stores::config::DeclaredLayout::TimeAndFlow),
            "the window that closed is the window that reopens"
        );
        let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
    }
}

#[test]
fn an_idle_frame_commit_allocates_nothing() {
    let (mut app, _evt, _cmd, _book) = test_app();
    let ctx = egui::Context::default();
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        let before = crate::work_meter::tally();
        for _ in 0..1000 {
            frame_calls::maintain_workspace(&mut app, ctx);
        }
        let work = crate::work_meter::tally().since(before);
        assert_eq!(work.allocs, 0);
        assert_eq!(work.alloc_bytes, 0);
        assert_eq!(work.reallocs, 0);
        assert_eq!(work.realloc_copy_bytes, 0);
    });
    assert!(!app.runtime.workspace.files.ui_state_path().exists());
}

#[test]
fn an_idle_or_pending_picker_allocates_nothing() {
    let (mut app, _evt, _cmd, _book) = test_app();
    for pending in [false, true] {
        let _sender = pending.then(|| pending_picker(&mut app, WorkspacePick::Import));
        let before = crate::work_meter::tally();
        for _ in 0..1000 {
            app.workspace_bundle_adapter().poll_picker();
            if pending {
                quantick_shell_runtime::workspace_picker::open_import(
                    app.runtime.workspace.picker_mut(),
                    crate::store_home::home,
                );
                let tab = &app.runtime.tabs[app.runtime.tabs.active_index()];
                let spec = tab.flow_pane.series.state.spec();
                let picker = app.runtime.workspace.picker_mut();
                quantick_shell_runtime::workspace_picker::open_export(
                    picker,
                    crate::store_home::home,
                    &tab.core.symbol,
                    spec,
                );
            }
        }
        let work = crate::work_meter::tally().since(before);
        assert_eq!(work.allocs, 0);
        assert_eq!(work.alloc_bytes, 0);
        assert_eq!(work.reallocs, 0);
        assert_eq!(work.realloc_copy_bytes, 0);
        assert_eq!(app.runtime.workspace.picker_open(), pending);
        assert_eq!(app.surfaces.toast.model_state.message(), None);
        assert!(app.runtime.workspace.files.session().recent().is_empty());
        assert!(!app.runtime.workspace.files.ui_state_path().exists());
    }
}
