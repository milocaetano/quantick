//! The launch phase applies the scenario inputs the composition root
//! captured, and reads nothing else: an app built without them opens as its
//! workspace left it, whatever the process environment holds.
use super::*;

#[test]
fn captured_scenario_inputs_reach_the_launch_phase() {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[
            ("QUANTICK_INVERTED", "1"),
            (
                "QUANTICK_CALLS",
                r#"[{"id": "dock.tab.open", "input": {"panel": "trades"}}]"#,
            ),
        ]),
        ..AppLaunch::default()
    };
    let (app, _evt, _cmd, _book) = test_app_with_launch(launch);
    assert!(app.active_tab().flow_pane.price_view.is_inverted());
    assert_eq!(app.surfaces.dock.tab(), Some(crate::dock::DockTab::Trades));
}

const COLLAPSE_CHARTS: &str = r#"[{"id": "layout.pane.collapse"}]"#;
const COLLAPSE_FLOW: &str = r#"[{"id": "layout.flow.collapse"}]"#;

#[test]
fn collapse_hooks_reach_each_rail_after_layout_selection() {
    for (name, value, flow, upper, lower) in [
        ("QUANTICK_CALLS", COLLAPSE_FLOW, true, false, false),
        ("QUANTICK_CONTEXT_UPPER_COLLAPSED", "1", false, true, false),
        ("QUANTICK_CONTEXT_LOWER_COLLAPSED", "1", false, false, true),
    ] {
        let launch = AppLaunch {
            scenario: crate::hooks::scenario_pairs(&[
                ("QUANTICK_LAYOUT", "time+time+flow"),
                (name, value),
            ]),
            ..AppLaunch::default()
        };
        let (app, _evt, _cmd, _book) = test_app_with_launch(launch);
        let tab = app.active_tab();
        assert_eq!(
            tab.canvas.layout,
            quantick_workspace::canvas_layout::CanvasLayout::TimeTimeAndFlow
        );
        assert_eq!(tab.canvas.folds().1, flow, "{name}");
        if upper || lower {
            assert_eq!(
                tab.canvas.context_collapsed_slots(),
                vec![upper, lower],
                "{name}"
            );
        }
    }
}

#[test]
fn listed_collapses_reach_both_horizontal_rails() {
    for (calls, context, flow) in [(COLLAPSE_CHARTS, true, false), (COLLAPSE_FLOW, false, true)] {
        let launch = AppLaunch {
            scenario: crate::hooks::scenario_pairs(&[
                ("QUANTICK_LAYOUT", "time+flow"),
                ("QUANTICK_CALLS", calls),
            ]),
            ..AppLaunch::default()
        };
        let (app, _evt, _cmd, _book) = test_app_with_launch(launch);
        let tab = app.active_tab();
        assert_eq!(
            tab.canvas.layout,
            quantick_workspace::canvas_layout::CanvasLayout::TimeAndFlow
        );
        assert_eq!(tab.canvas.folds().0, context, "{calls}");
        assert_eq!(tab.canvas.folds().1, flow, "{calls}");
    }
}

fn launched_with(pairs: &[(&str, &str)]) -> QuantickApp {
    let scenario = crate::hooks::scenario_pairs(pairs);
    let launch = AppLaunch {
        scenario,
        ..AppLaunch::default()
    };
    test_app_with_launch(launch).0
}

/// The journal's events of `kind`, each with the client it names.
fn journaled(app: &QuantickApp, kind: &str) -> Vec<String> {
    let access = app.control.control_access.as_ref().unwrap();
    let events = access.journal().read(1, 256, 1 << 20).events;
    let of_kind = events.iter().filter(|event| event.kind.as_str() == kind);
    of_kind
        .map(|event| event.actor.as_ref().unwrap().client_name.clone())
        .collect()
}

#[test]
fn a_listed_call_switches_the_lane_as_the_launch_agent() {
    let list = r#"[{"id": "layers.visibility.set", "input": {"tab_id": {tab_id},
        "pane_id": {pane_id}, "layer_id": "tape_chart", "visible": false}}]"#;
    let app = launched_with(&[("QUANTICK_CALLS", list)]);
    assert!(!app.active_tab().tape().cached_config().lane_enabled());
    let kind = quantick_control_wire::layers::EVENT_KIND;
    assert_eq!(journaled(&app, kind), ["launch hook (agent)"]);
}

#[test]
fn a_listed_save_writes_the_desk_through_its_call() {
    let app = launched_with(&[("QUANTICK_CALLS", r#"[{"id": "desk.save"}]"#)]);
    assert!(app.runtime.workspace.files.session().saved());
    let kind = quantick_control_handlers::desk::DESK_SAVED_EVENT_KIND;
    assert_eq!(journaled(&app, kind), ["launch hook (agent)"]);
}

/// Every example the migration table gives is accepted before the first frame,
/// so a script can copy its row; each call's own tests hold what it does.
#[test]
fn every_example_of_the_migration_table_runs() {
    let doc = include_str!("../../../../../docs/ui-harness/launch-calls.md");
    let rows = doc
        .lines()
        .filter(|line| line.starts_with("| ") && line.contains("`[{"));
    let mut ran = 0;
    for row in rows {
        let example = row.split('`').rfind(|cell| cell.starts_with('['));
        let example = example.unwrap_or_else(|| panic!("no example: {row}"));
        let mut app = launched_with(&[("QUANTICK_LAYOUT", "time+flow")]);
        let at = (app.runtime.tabs.active_id(), app.active_tab().flow_pane.id);
        let calls = quantick_control_wire::launch_calls::listed(example, at).expect(example);
        for call in calls {
            let launch = quantick_control_wire::local_invoke::ActionOrigin::LaunchHook;
            let id = call.id;
            let answer = app.run_hook_action(call, launch);
            assert!(answer.is_ok(), "{id}: {answer:?}");
            ran += 1;
        }
    }
    assert!(ran >= 13, "one example a retired hook, {ran} ran");
}

/// A launch hook's call is one launch's environment: a replaying tab's
/// control trace never records it, or every later run of the recording would
/// replay what one launch asked for. A frame-time hook (annotate, notify)
/// acts as a connected agent does, and its call stays traced.
#[test]
fn a_launch_hooks_call_never_lands_in_a_replays_control_trace() {
    use quantick_feed::replay::test_support::detached_link;
    let dir = crate::scratch::ScratchDir::new("launch-hook-trace");
    let session = recording_at(&dir);
    let sidecar = quantick_control_host::trace::ReplayTraceFile::path_for(&session.path);
    let (mut app, _commands) = app_with_history(12);
    crate::shell::play_detached(app.active_tab_mut(), detached_link(session));
    let tab = app.runtime.tabs.active_id();
    let pane = app.active_tab().flow_pane.id;
    let list = r#"[{"id": "chart.price_axis.set", "input": {"tab_id": {tab_id}, "pane_id":
        {pane_id}, "mode": {"kind": "manual", "low": "90", "high": "110"}}}]"#;
    let calls = quantick_control_wire::launch_calls::listed(list, (tab, pane)).unwrap();
    let [call]: [_; 1] = calls.try_into().unwrap();
    let capability = quantick_control_wire::price_axis::PRICE_AXIS_CAPABILITY_ID;
    let traced = || std::fs::read_to_string(&sidecar).unwrap_or_default();

    let launch = quantick_control_wire::local_invoke::ActionOrigin::LaunchHook;
    _ = app.run_hook_action(call.clone(), launch);
    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.price_view.manual_range(), Some((90.0, 110.0)));
    assert!(!traced().contains(capability), "{}", traced());

    let frame_hook = quantick_control_wire::local_invoke::ActionOrigin::Remote;
    _ = app.run_hook_action(call, frame_hook);
    assert!(
        traced().contains(capability),
        "a frame-time hook's call is traced"
    );
}

#[test]
fn an_app_without_scenario_inputs_applies_no_scenario() {
    let (app, _evt, _cmd, _book) = test_app();
    assert!(!app.active_tab().flow_pane.price_view.is_inverted());
    assert_ne!(app.surfaces.dock.tab(), Some(crate::dock::DockTab::Trades));
}

/// Holds a per-thread write refusal for one test and lifts it on drop.
struct RefusalOnThisThread;

impl RefusalOnThisThread {
    fn hold(reason: Option<quantick_workspace::write_refusal::WritesRefused>) -> Self {
        quantick_workspace::write_refusal::refuse_writes_on_this_thread(reason);
        Self
    }
}

impl Drop for RefusalOnThisThread {
    fn drop(&mut self) {
        quantick_workspace::write_refusal::refuse_writes_on_this_thread(None);
    }
}

/// Decision DS7. A capture run's store-isolation hook set against a default
/// build (which registers configuration only) would otherwise save the run
/// over the trader's cockpit: the session writes no store, and the status
/// line says so for as long as it runs.
#[test]
fn a_stray_store_hook_in_a_default_build_turns_saving_off_and_says_so() {
    let environment = ["QUANTICK_CONFIG", "QUANTICK_UI_STATE", "PATH"];
    let reason = crate::launch::persistence_refusal(crate::hooks::unknown_hooks(
        environment.into_iter(),
        &crate::hooks::configuration_names(),
    ));
    let refused = reason.clone().expect("the stray hook refuses writes");
    assert_eq!(refused.hooks, ["QUANTICK_UI_STATE"]);
    let reason_text = refused.to_string();
    assert!(reason_text.contains("QUANTICK_UI_STATE"), "{reason_text}");
    assert!(!reason_text.contains("QUANTICK_CONFIG"), "{reason_text}");
    let _refusal = RefusalOnThisThread::hold(reason);

    let dir = crate::scratch::thread_dir("ds7-refused");
    let workspace = dir.join("ui-state.toml");
    assert!(quantick_stores::ui_state::save(&workspace, &Workspace::default()).is_err());
    let layouts = quantick_stores::layouts::save(
        &dir.join("layouts.toml"),
        &quantick_workspace::layout_document::LayoutBook::default(),
    );
    assert!(layouts.is_err());
    let layers = dir.join("chart-layers.toml");
    assert!(quantick_stores::chart_layers::save(&layers, &Default::default()).is_err());
    assert_eq!(
        std::fs::read_dir(&dir).map_or(0, |entries| entries.count()),
        0,
        "no store file, and no partial one, is written"
    );

    let (app, _evt, _cmd, _book) = test_app();
    let notice = app.status_model().saves_off;
    assert!(
        notice
            .as_deref()
            .is_some_and(|text| text.contains("QUANTICK_UI_STATE")),
        "{notice:?}"
    );
    // And an agent reads it without the pixels: `health.summary` names it.
    assert_eq!(
        health_saves_off(&app),
        serde_json::json!(["QUANTICK_UI_STATE"])
    );
}

/// `health.summary`'s `saves_off_unread_hooks`, `Null` when absent.
fn health_saves_off(app: &QuantickApp) -> serde_json::Value {
    let scope = observer_scope("health.summary");
    let snapshot = crate::control::standard_registry()
        .unwrap()
        .capture(app, &observer_instance(), std::slice::from_ref(&scope))
        .unwrap()
        .into_serialized()
        .unwrap();
    snapshot.scopes[&scope].value["saves_off_unread_hooks"].clone()
}

/// Opening a workspace file and forgetting the saved workspace write the
/// cockpit too, so a saves-off session (DS7) does neither.
#[test]
fn a_saves_off_session_neither_opens_a_workspace_nor_forgets_one() {
    let source = crate::scratch::thread_dir("ds7-import-source");
    let saved = source.join(quantick_stores::ui_state::UI_STATE_FILE);
    quantick_stores::ui_state::save(&saved, &Default::default()).unwrap();
    let stores = crate::store_home::COCKPIT_STORES;
    let bundle =
        quantick_stores::bundle::capture("other", stores, &|store| source.join(store.file))
            .expect("capture");

    let live = crate::scratch::thread_dir("ds7-import-live");
    let live_state = live.join(quantick_stores::ui_state::UI_STATE_FILE);
    // The live file differs from the bundle, so an import would show.
    let before = format!(
        "# the trader's own
{}",
        std::fs::read_to_string(source.join(quantick_stores::ui_state::UI_STATE_FILE)).unwrap()
    );
    std::fs::write(&live_state, &before).unwrap();

    let _refusal =
        RefusalOnThisThread::hold(Some(quantick_workspace::write_refusal::WritesRefused {
            hooks: vec!["QUANTICK_UI_STATE".to_owned()],
        }));
    let error = quantick_stores::bundle::apply(&bundle, stores, &|store| live.join(store.file))
        .expect_err("the import is refused");
    assert!(error.to_string().contains("saving is off"), "{error}");
    assert!(
        !quantick_stores::ui_state::forget(&live_state),
        "forgetting is refused"
    );
    assert_eq!(std::fs::read_to_string(&live_state).unwrap(), before);
    let names: Vec<_> = std::fs::read_dir(&live)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "no staged import file either: {names:?}");
}

/// The same scan over configuration alone refuses nothing, and saving works.
/// Agent access at launch is configuration: a default build launched with it
/// still saves.
#[test]
fn configuration_alone_keeps_saving_on() {
    let environment = [
        "QUANTICK_CONFIG",
        "QUANTICK_BUBBLES",
        "QUANTICK_GIT_COMMIT",
        "QUANTICK_CONTROL_ACCESS",
    ];
    let reason = crate::launch::persistence_refusal(crate::hooks::unknown_hooks(
        environment.into_iter(),
        &crate::hooks::configuration_names(),
    ));
    assert_eq!(reason, None);
    let _refusal = RefusalOnThisThread::hold(reason);

    let dir = crate::scratch::thread_dir("ds7-allowed");
    let workspace = dir.join("ui-state.toml");
    assert!(quantick_stores::ui_state::save(&workspace, &Workspace::default()).is_ok());
    assert!(workspace.is_file());
    let (app, _evt, _cmd, _book) = test_app();
    assert_eq!(app.status_model().saves_off, None);
    assert_eq!(health_saves_off(&app), serde_json::Value::Null);
}

/// `QUANTICK_STRATEGY_DEMO=alarm-badge` stages through the app's own drawing
/// and arming paths, once; the scene is `quantick_ui_model::harness::strategy_demo`'s.
#[test]
fn the_alarm_badge_demo_places_its_region_and_arms_an_alarm_only_instance() {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[("QUANTICK_STRATEGY_DEMO", "alarm-badge")]),
        ..AppLaunch::default()
    };
    let (mut app, _commands) = app_with_history_and_launch(60, launch);
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    let stage = |app: &mut QuantickApp| {
        let o = crate::app::GatewayPort::workspace_calls(app).bound();
        let alerts = &mut *o.audio.alerts;
        super::super::demo_hooks::apply_strategy_demo(
            o.runtime,
            o.surfaces,
            &mut o.chrome.harness,
            alerts,
        );
    };
    stage(&mut app);
    stage(&mut app);
    let (pane, strategies) = app
        .active_tab_mut()
        .pane_with_strategies(crate::pane::PaneSide::Flow);
    let [region] = pane.drawings.items() else {
        panic!("the hook stages one region, once");
    };
    assert_eq!(region.name.as_deref(), Some("demo region"));
    let instance = strategies
        .anchors
        .for_drawing(region.id)
        .expect("an instance is armed on the region");
    assert!(instance.alarm_only());
    assert_eq!(
        instance.mark,
        quantick_strategy::anchors::AlarmMark::Preview
    );
}
