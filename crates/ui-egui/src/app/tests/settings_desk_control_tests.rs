//! `settings.open` and `desk.*` over the control plane, and the retired name.
use super::*;
use quantick_control_handlers::layout::LayoutOwner as _;

use quantick_control::error::{ControlError, codes};
use quantick_control_handlers::desk::{DESK_FORGOTTEN_EVENT_KIND, DESK_SAVED_EVENT_KIND};
use quantick_control_wire::settings_sections::{SettingSwitch, SettingsAct, SettingsSection};
use quantick_stores::candle_settings::ChartSettingsTab::{Candles, Footprint};
use quantick_ui_model::settings_window::Action;

const DESK_SCOPES: &[&str] = &["cockpit", "cockpit.layout", "cockpit.desk"];

fn failure(response: &quantick_control::envelope::ResponseEnvelope) -> &ControlError {
    match &response.outcome {
        ResponseOutcome::Failure { error } => error,
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// A window with a scratch workspace file and a live gateway granting
/// everything the desk calls need.
fn granted(name: &str) -> (QuantickApp, egui::Context, std::path::PathBuf) {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state(name));
    run_frame(&mut app, &ctx);
    let directory = gateway_test_directory(name);
    grant_annotate_for_test(&mut app, "all-reads,cockpit,cockpit.layout,cockpit.desk");
    enable_test_gateway(&mut app, &ctx, &directory, 4);
    (app, ctx, directory)
}

#[test]
fn settings_open_needs_a_grant_shows_each_section_and_the_scene_says_which() {
    const CAPABILITY: &str = "settings.open";
    let (mut app, ctx, directory) = granted("settings-open-control");
    let mut observer = connect(&directory, &options("observer", &[]));
    let mut client = cockpit_client(&directory);

    let (denied, _) = unkeyed_call(&mut app, &mut observer, CAPABILITY, json!({}));
    assert_eq!(failure(&denied).code.as_str(), codes::PERMISSION_DENIED);
    assert!(app.surfaces.settings_window.model_state.shown().is_none());

    let (shown, _) = unkeyed_call(&mut app, &mut client, CAPABILITY, json!({}));
    assert_eq!(success_result(&shown)["section"], "display");
    let section = SettingsSection::Recording;
    let input = json!({ "section": "recording" });
    unkeyed_call(&mut app, &mut client, CAPABILITY, input);
    let shown = app.surfaces.settings_window.model_state.shown();
    assert_eq!(shown, Some(section));
    let scene = observer_scene(&app);
    let control = scene_control(&scene, section.control_id());
    assert_eq!(control["selected"], true);
    let agent = json!({ "section": "agent_access" });
    let (refused, _) = unkeyed_call(&mut app, &mut client, CAPABILITY, agent);
    assert_eq!(failure(&refused).code.as_str(), codes::PERMISSION_DENIED);
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn workspace_save_is_refused_by_a_code_naming_both_successors() {
    let (mut app, ctx, directory) = granted("workspace-save-retired");
    let saved = app.runtime.workspace.files.session().saved();
    for profile in [options("observer", &[]), options("cockpit", COCKPIT_SCOPES)] {
        let mut client = connect(&directory, &profile);
        let (refused, _) = unkeyed_call(&mut app, &mut client, "workspace.save", json!({}));
        let error = failure(&refused);
        assert_eq!(error.code.as_str(), codes::CAPABILITY_RETIRED);
        let details = error.context.details.as_ref().unwrap();
        let successors = json!(["desk.save", "workspace.save_to"]);
        assert_eq!(details["successors"], successors);
        assert_eq!(details["planned"], json!([]));
        assert!(error.message.contains("desk.save"));
        assert!(error.message.contains("workspace.save_to"));
        assert!(!error.message.contains("not built"));
    }
    assert_eq!(app.runtime.workspace.files.session().saved(), saved);
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn desk_save_writes_the_file_and_forget_removes_it() {
    let (mut app, ctx, directory) = granted("desk-save-forget");
    let mut observer = connect(&directory, &options("observer", &[]));
    let (denied, _) = unkeyed_call(&mut app, &mut observer, "desk.save", json!({}));
    assert_eq!(failure(&denied).code.as_str(), codes::PERMISSION_DENIED);
    assert!(!app.runtime.workspace.files.session().saved());

    let mut layout = cockpit_client(&directory);
    for capability in ["desk.save", "desk.forget", "desk.export", "desk.import"] {
        let (denied, _) = unkeyed_call(&mut app, &mut layout, capability, json!({}));
        assert_eq!(
            failure(&denied).code.as_str(),
            codes::PERMISSION_DENIED,
            "{capability} takes the desk's own grant"
        );
    }
    assert!(!app.runtime.workspace.picker_mut().is_open());

    let mut client = connect(&directory, &options("cockpit", DESK_SCOPES));
    let (saved, _) = unkeyed_call(&mut app, &mut client, "desk.save", json!({}));
    assert_eq!(success_result(&saved)["written"], true);
    assert!(app.runtime.workspace.files.session().saved());

    let (forgotten, _) = unkeyed_call(&mut app, &mut client, "desk.forget", json!({}));
    assert_eq!(success_result(&forgotten)["written"], true);
    assert!(!app.runtime.workspace.files.session().saved());
    let (again, _) = unkeyed_call(&mut app, &mut client, "desk.forget", json!({}));
    assert_eq!(
        success_result(&again)["written"],
        false,
        "nothing left to forget"
    );

    let kinds = journal_kinds(&app);
    assert!(kinds.iter().any(|kind| kind == DESK_SAVED_EVENT_KIND));
    assert!(kinds.iter().any(|kind| kind == DESK_FORGOTTEN_EVENT_KIND));
    disable_test_gateway(&mut app, &ctx);
}

/// The menu's Reset is live on a file of standing choices alone and clears it,
/// which an agent's call leaves alone.
#[test]
fn the_reset_row_clears_a_file_that_holds_no_desk_and_journals() {
    use crate::app::tests::menu_bar_tests::{click_bundle_label, open_bundle_menu};
    let (mut app, ctx, directory) = granted("desk-reset-row");
    assert!(app.commit_desk(DeskWrite::ReplayDayBefore(true)));
    let mut client = connect(&directory, &options("cockpit", DESK_SCOPES));
    let (asked, _) = unkeyed_call(&mut app, &mut client, "desk.forget", json!({}));
    assert_eq!(success_result(&asked)["written"], false);
    assert!(app.runtime.workspace.files.session().saved());

    let menu = open_bundle_menu(&mut app, &ctx, TEST_WINDOW);
    click_bundle_label(&mut app, &ctx, TEST_WINDOW, &menu, "Reset startup desk");
    assert!(!app.runtime.workspace.files.session().saved());
    assert!(!app.runtime.workspace.files.ui_state_path().exists());
    let kinds = journal_kinds(&app);
    let rows = kinds
        .iter()
        .filter(|kind| *kind == DESK_FORGOTTEN_EVENT_KIND);
    assert_eq!(
        rows.count(),
        1,
        "the click journals, the empty call did not"
    );
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn desk_save_reports_a_layout_write_failure_and_retries() {
    let (mut app, ctx, directory) = granted("desk-save-layout-refusal");
    app.layout_adapter()
        .create_layout(Some("Research"))
        .unwrap();
    let path = app.runtime.workspace.files.ui_state_path().to_owned();
    let before = std::fs::read(&path).ok();
    let obstacle = app
        .runtime
        .workspace
        .files
        .layouts()
        .path()
        .with_extension("toml.tmp");
    std::fs::create_dir(&obstacle).unwrap();
    let mut client = connect(&directory, &options("cockpit", DESK_SCOPES));
    let (refused, _) = unkeyed_call(&mut app, &mut client, "desk.save", json!({}));
    assert_eq!(success_result(&refused)["written"], false);
    assert_eq!(std::fs::read(&path).ok(), before);
    assert!(!app.runtime.workspace.files.session().saved());
    std::fs::remove_dir(obstacle).unwrap();
    let (saved, _) = unkeyed_call(&mut app, &mut client, "desk.save", json!({}));
    assert_eq!(success_result(&saved)["written"], true);
    assert!(app.runtime.workspace.files.session().saved());
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn immediate_drawing_preference_uses_the_just_selected_manual_configuration_policy() {
    let (mut app, ctx, _directory) = granted("drawing-policy-without-frame");
    let call = |app: &mut QuantickApp, capability: &str, input| {
        app.control_action(
            capability,
            1,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            input,
        )
        .unwrap()
    };
    call(&mut app, "workspace.autosave.set", json!({ "on": true }));
    run_frame(&mut app, &ctx);
    app.layout_adapter().flush_layouts();
    let path = app.runtime.workspace.files.layouts().path().to_owned();
    let quantick_stores::layouts::Loaded::Book(before) = quantick_stores::layouts::load(&path)
    else {
        panic!("the automatic configuration was saved");
    };
    call(&mut app, "workspace.autosave.set", json!({ "on": false }));
    call(
        &mut app,
        "layout.tab.create",
        json!({ "name": "Pending manual" }),
    );
    let pending = app.runtime.workspace.files.layouts().book().active_id();
    let tab = app.runtime.tabs.active_id();
    let pane = app.active_tab().focused_pane().id;
    let answer = call(
        &mut app,
        "chart.drawings.autosave.set",
        json!({ "tab_id": tab.to_string(), "pane_id": pane.to_string(), "on": false }),
    );
    assert_eq!(answer["on"], false);
    let quantick_stores::layouts::Loaded::Book(after) = quantick_stores::layouts::load(&path)
    else {
        panic!("the reserved configuration is readable");
    };
    assert!(
        after.get(pending).is_none(),
        "the drawing preference must not save the pending layout"
    );
    assert_eq!(after.layouts(), before.layouts());
    assert_eq!(after.active_id(), before.active_id());
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn the_reopen_choice_leaves_the_saved_desk_alone() {
    let (mut app, ctx, directory) = granted("desk-reopen-standing");
    let mut client = cockpit_client(&directory);
    let before = app.runtime.workspace.files.session().save_on_exit();
    let input = json!({ "reopen": !before });
    let (moved, _) = unkeyed_call(&mut app, &mut client, "desk.reopen_on_launch.set", input);
    assert_eq!(success_result(&moved)["written"], true);
    let file = quantick_stores::ui_state::load(app.runtime.workspace.files.ui_state_path());
    assert_eq!(file.save_on_exit, !before);
    assert!(
        file.tabs.is_empty(),
        "writing the choice did not make what is on screen the startup desk"
    );
    assert!(
        !app.runtime.workspace.files.session().saved(),
        "a choice is not a desk"
    );
    let mut desk = connect(&directory, &options("cockpit", DESK_SCOPES));
    let (forget, _) = unkeyed_call(&mut app, &mut desk, "desk.forget", json!({}));
    assert_eq!(success_result(&forget)["written"], false);
    let file = quantick_stores::ui_state::load(app.runtime.workspace.files.ui_state_path());
    assert_eq!(file.save_on_exit, !before, "the choice survives");
    disable_test_gateway(&mut app, &ctx);
}

#[test]
fn the_agent_on_pill_is_amber_and_opens_agent_access() {
    let (mut app, ctx, _directory) = granted("agent-pill");
    let output = run_frame(&mut app, &ctx);
    let label = quantick_control_wire::window_menu::AGENT_PILL_LABEL;
    assert_eq!(label, "Agent on");
    assert!(painted_text_center(&output, label).is_some());
    assert!(painted_text_center(&output, "agent").is_none());
    let amber = output.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(text)
            if text.galley.text() == label
                && text.galley.job.sections[0].format.color == crate::theme::AMBER)
    });
    assert!(amber, "the pill's words wear amber");
    let pill = app.chrome.title_bar.control_rect("agent").unwrap();
    click_sized(&mut app, &ctx, TEST_WINDOW, pill.center());
    run_frame(&mut app, &ctx);
    assert_eq!(
        app.surfaces.settings_window.model_state.shown(),
        Some(SettingsSection::AgentAccess)
    );
    let output = run_frame(&mut app, &ctx);
    for row in ["Local agent access", "Manage clients…"] {
        assert!(painted_text_center(&output, row).is_some(), "{row}");
    }
    disable_test_gateway(&mut app, &ctx);
}

/// The named call lands on the owners the rows' clicks reach, and what it
/// answers is what the workspace summary reads back.
#[test]
fn settings_set_moves_the_rows_owners_and_the_summary_agrees() {
    let (mut app, ctx, directory) = granted("settings-set");
    let mut client = cockpit_client(&directory);
    let (perf, progressive) = (
        !app.runtime.switches.on(SettingSwitch::PerfReadings),
        !app.runtime.history.progressive_history,
    );
    let lead_in = !app.runtime.history.venue_lead_in;
    let input = json!({ "timezone_offset_minutes": 60, "perf_readings": perf,
        "progressive_history": progressive, "venue_lead_in": lead_in });
    let (set, _) = unkeyed_call(&mut app, &mut client, "settings.set", input);
    let answer = success_result(&set);
    assert_eq!(app.runtime.tz, quantick_engine::civil::TzOffset::new(60));
    let shown = app.runtime.switches.on(SettingSwitch::PerfReadings);
    assert_eq!(shown, perf);
    assert_eq!(app.runtime.history.progressive_history, progressive);
    assert_eq!(app.runtime.history.venue_lead_in, lead_in);
    let mut registry = crate::control::standard_registry().unwrap();
    let scope = observer_scope("workspace.summary");
    let capture = (registry.capture(&app, &observer_instance(), std::slice::from_ref(&scope)))
        .unwrap()
        .into_serialized()
        .unwrap();
    let summary = &capture.scopes[&scope].value;
    for (field, read) in [
        ("timezone_offset_minutes", "timezone_offset_minutes"),
        ("perf_readings", "performance_readings_visible"),
        ("progressive_history", "progressive_venue_history"),
        ("venue_lead_in", "venue_lead_in"),
    ] {
        assert_eq!(answer[field], summary[read], "{field}");
    }
    disable_test_gateway(&mut app, &ctx);
}

/// Agent access, the section no connection may open, opens by the trader's hand.
#[test]
fn the_agent_access_section_opens_by_hand_with_agent_access_off() {
    let (mut app, _, _, _) = test_app();
    assert_agent_access_off(&app);
    let ask = crate::app::menu_bar::MenuCommand::settings(SettingsSection::AgentAccess);
    crate::app::menu_bar::apply_menu_command_on(&mut app, &egui::Context::default(), ask);
    let shown = app.surfaces.settings_window.model_state.shown();
    assert_eq!(shown, Some(SettingsSection::AgentAccess));
}

#[test]
fn record_deals_by_default_flips_by_hand_with_agent_access_off() {
    let (mut app, _, _, _) = test_app();
    assert_agent_access_off(&app);
    let record = app.chrome.record_deals != Some(true);
    press_settings(&mut app, Action::Row(SettingsAct::RecordDeals(record)));
    assert_eq!(app.chrome.record_deals, Some(record));
}

#[test]
fn the_appearance_row_opens_candles_by_hand_with_agent_access_off() {
    let (mut app, _, _, _) = test_app();
    assert_agent_access_off(&app);
    let mut layers = app.layers();
    layers.settings_host().open_target_settings(Footprint, None);
    press_settings(&mut app, Action::Row(SettingsAct::OpenAppearance));
    let shown = app.surfaces.chart_settings.model_state.shown();
    assert_eq!(shown, Some(Candles));
}
