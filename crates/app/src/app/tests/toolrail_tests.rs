use super::*;

/// A star clicked is a star kept, on the frame it was clicked. Waiting for
/// a clean exit means one crash — or one session that ends any other way —
/// costs the trader the rail they curated.
#[test]
fn starring_a_tool_reaches_the_disk_on_the_spot() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-written"));
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    assert_eq!(
        ui_state::load(app.runtime.workspace.files.ui_state_path()).favorite_tools,
        vec!["measure".to_owned()],
        "the star is on disk with nobody having saved the workspace"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

/// Unstarring is a choice too — it must reach the disk exactly as starring
/// does, or a tool the trader took off the rail would be back tomorrow.
#[test]
fn unstarring_a_tool_reaches_the_disk_too() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-removed"));
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    assert!(
        ui_state::load(app.runtime.workspace.files.ui_state_path())
            .favorite_tools
            .is_empty(),
        "the rail the trader emptied stays empty"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

/// Autosave governs the arrangement, never the rail: a trader who switched
/// it off to stop their layout drifting has not asked to rebuild their
/// tools every session. And the write that keeps the stars must carry
/// nothing else — no tabs, and not autosave switched back on.
#[test]
fn starring_a_tool_is_written_with_autosave_off_and_drags_nothing_along() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-no-autosave"));
    app.runtime
        .workspace
        .files
        .session_mut()
        .set_save_on_exit(false);
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    let file = ui_state::load(app.runtime.workspace.files.ui_state_path());
    assert_eq!(
        file.favorite_tools,
        vec!["measure".to_owned()],
        "the star survives autosave being off"
    );
    assert!(
        file.tabs.is_empty(),
        "one standing choice was written, not the cockpit around it"
    );
    assert!(
        !file.save_on_exit,
        "and the trader's autosave switch stayed off"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

/// Restoring a saved list is not the trader making a choice, so it must
/// not write one back — otherwise every launch rewrites the file for
/// nothing, and a startup that read a stale list would cement it.
#[test]
fn restoring_the_saved_stars_writes_nothing() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-restore"));
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);
    run_frame(&mut app, &ctx);

    assert!(
        !app.runtime.workspace.files.ui_state_path().exists(),
        "a restore is not a save: nothing was written"
    );
}

/// Reset throws away the *startup arrangement*. The stars were never part
/// of it, so they survive — like the bookmarks beside them, and the file
/// stays on disk to hold them.
#[test]
fn resetting_the_startup_layout_keeps_the_starred_tools() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("reset-stars"));
    app.commit_desk(DeskWrite::Save("test"));
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    app.commit_desk(DeskWrite::Forget);

    let file = ui_state::load(app.runtime.workspace.files.ui_state_path());
    assert_eq!(
        file.favorite_tools,
        vec!["measure".to_owned()],
        "resetting a layout is not asking to rebuild the rail"
    );
    assert!(file.tabs.is_empty(), "and the arrangement really was reset");
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

/// The rail a validation run wears is a costume, not a choice.
///
/// `QUANTICK_TOOL_FAVORITES` stages a pinned rail so a screenshot can
/// reach a state that would otherwise take clicks. Since a star now
/// reaches the disk the moment it is clicked, a run that toggles one would
/// write the harness's list into the trader's own workspace — the failure
/// the replay browser's stored pick already guards for `QUANTICK_REPLAY_DIR`.
#[test]
fn a_staged_rail_is_never_written_down() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-staged"));
    app.runtime.workspace.files.session_mut().stage_favorites();

    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    assert!(
        !app.runtime.workspace.files.ui_state_path().exists(),
        "a staged rail leaves no trace in the trader's workspace"
    );
}

/// Starring a tool is not saving a layout.
///
/// `workspace_saved` answers "is there a startup arrangement to reset?".
/// On a fresh install the Reset entry is disabled and says "Nothing saved
/// yet"; a star must not light it up, because clicking it would then
/// promise to forget an arrangement nobody ever saved.
#[test]
fn starring_a_tool_does_not_pretend_a_layout_was_saved() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-not-a-layout"));
    app.runtime.workspace.files.session_mut().set_saved(false);

    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    assert!(
        !app.runtime.workspace.files.session().saved(),
        "a star is a standing choice, not a saved arrangement"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

/// An empty list in a file is silence, not an order to empty the rail.
///
/// The format cannot tell "the trader starred nothing" from "this file
/// predates the field" or "this bundle came from an install that never
/// saved a cockpit" — and this same function restores an *imported*
/// workspace mid-session, where acting on that silence would throw away a
/// curated rail on the strength of a key nobody wrote.
#[test]
fn a_restored_workspace_with_no_stars_leaves_the_rail_alone() {
    let (mut app, _evt, _cmd, _book) = test_app();
    app.surfaces.toolrail.set_favorites(&["measure".to_owned()]);

    let config = app.config.clone();
    app.arrangement_adapter().restore_workspace(
        ui_state::Workspace::new(true, None, 0, Vec::new(), None).restore(&config),
    );

    assert_eq!(
        app.workspace_state().starred_tool_ids(),
        vec!["measure".to_owned()],
        "silence about the stars is not an instruction to drop them"
    );
}

/// The end-to-end promise, at the seam that used to break it: stars saved
/// by one session are on the rail of the next one, whatever the
/// arrangement in between says.
#[test]
fn the_next_session_opens_on_the_stars_the_last_one_left() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(50);
    app.runtime
        .workspace
        .files
        .set_ui_state_path(scratch_ui_state("star-next-session"));
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);

    // A second session reading the same file, restoring as startup does.
    let (mut next, _commands) = app_with_history(50);
    next.runtime
        .workspace
        .files
        .set_ui_state_path(app.runtime.workspace.files.ui_state_path().to_path_buf());
    let saved =
        ui_state::load(next.runtime.workspace.files.ui_state_path()).restore(&next.config.clone());
    next.arrangement_adapter().restore_workspace(saved);

    assert_eq!(
        next.workspace_state().starred_tool_ids(),
        vec!["measure".to_owned()],
        "the rail opens on what the trader starred"
    );
    let _ = std::fs::remove_file(app.runtime.workspace.files.ui_state_path());
}

#[test]
fn a_rail_folded_away_puts_no_tools_on_a_screen_that_does_not_show_them() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    run_frame(&mut app, &ctx);
    let visible = scene_control_ids(&observer_scene(&app));
    assert!(
        visible.iter().any(|id| id == "tool_rail.tool.pointer"),
        "the rail opens with the pointer armed"
    );

    app.surfaces.toolrail.toggle_visible();
    run_frame(&mut app, &ctx);
    let folded = scene_control_ids(&observer_scene(&app));
    assert!(
        !folded.iter().any(|id| id.starts_with("tool_rail.")),
        "a rail nobody can see contributes no controls"
    );
    // The scene is what is on screen, so folding the rail away removes its
    // tools rather than listing them as unavailable — but everything that
    // is still painted keeps the name it had.
    for id in folded {
        assert!(visible.contains(&id), "{id} appeared out of nowhere");
    }
}

#[test]
fn toolrail_multi_event_frame_preserves_effect_order() {
    use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
    use quantick_ui_model::tool_rail::{Effect, Intent};
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(12);
    let mut response = crate::surfaces::SurfaceResponse::default();
    app.surfaces.toolrail.with_updates(
        |effect| response.model_effects.extend(effect.model_effects),
        |_, session| {
            session.update(Intent::Arm(Tool::Crosshair));
            session.update(Intent::SetAllHidden(true));
            session.update(Intent::SetManagerOpen(true));
            session.update(Intent::SetAllHidden(false));
            session.update(Intent::SetManagerOpen(false));
            session.update(Intent::SetAllLocked(true));
            session.update(Intent::RequestMagnet);
            session.update(Intent::Arm(Tool::Pointer));
        },
    );
    assert_eq!(
        response.model_effects,
        vec![
            crate::surfaces::HostEffect::ToolRail(vec![Effect::SetAllHidden(true)]),
            crate::surfaces::HostEffect::ToolRail(vec![Effect::SetManagerOpen(true)]),
            crate::surfaces::HostEffect::ToolRail(vec![Effect::SetAllHidden(false)]),
            crate::surfaces::HostEffect::ToolRail(vec![Effect::SetManagerOpen(false)]),
            crate::surfaces::HostEffect::ToolRail(vec![Effect::SetAllLocked(true)]),
        ]
    );
    assert!(
        !app.surfaces.toolrail.magnet(),
        "a queued magnet request is unconfirmed"
    );
    let requested = app
        .surfaces
        .toolrail
        .take_magnet_request()
        .expect("one magnet request");
    crate::control::flip_rail_magnet(&mut app, requested);
    assert_eq!(
        app.surfaces.toolrail.take_magnet_request(),
        None,
        "the request settles once"
    );
    let tab = app
        .runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index());
    let drawings = &mut tab.flow_pane.drawings;
    super::super::frame::settle_rail_effects(response, drawings, &mut app.surfaces.drawing_chrome);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |_| {
            assert!(
                !drawings.all_hidden(),
                "queued hide/show settles before canvas"
            );
            assert!(
                !drawings.all_locked(),
                "empty-store lock policy stays in Drawings"
            );
            assert!(!app.surfaces.drawing_chrome.manager_open());
            assert_eq!(app.surfaces.toolrail.tool(), Tool::Pointer);
            assert!(
                app.surfaces.toolrail.magnet(),
                "confirmed magnet is visible to the same canvas"
            );
        });
    });
    assert!(drawings.undo(), "show created an undo entry");
    assert!(drawings.all_hidden(), "undo proves hide preceded show");
    assert!(drawings.undo(), "hide created one earlier entry");
    assert!(!drawings.all_hidden());
    assert!(!drawings.undo(), "each queued effect settled only once");
}

/// A launch hook table, fed through `fixed_env`, never the process environment.
type Env = &'static [(&'static str, &'static str)];

const LAUNCH_CASES: &[(&str, Env)] = &[
    (
        "valid",
        &[
            ("QUANTICK_DRAWING_TOOL", " horizontal-line "),
            ("QUANTICK_DRAWING_MAGNET", "1"),
            ("QUANTICK_TOOL_FAVORITES", "measure, horizontal-line"),
            ("QUANTICK_TOOLBOX_DOCK", "top"),
            ("QUANTICK_TOOLBAR_SCROLL", "42.5"),
            ("QUANTICK_TOOLBOX_FLYOUT", "lines"),
        ],
    ),
    (
        "favorites-unknown",
        &[("QUANTICK_TOOL_FAVORITES", "no-such-tool")],
    ),
    ("scroll-end", &[("QUANTICK_TOOLBAR_SCROLL", " end ")]),
];

#[test]
fn launch_hooks_override_the_restored_rail_and_stage_their_stars() {
    let (seed, _, _, _) = test_app();
    let mut workspace = seed.workspace_state().capture_workspace();
    workspace.tabs.clear();
    workspace.favorite_tools = vec!["measure".into()];
    workspace.chrome.as_mut().unwrap().rail_dock = ui_state::SavedRailDock::Bottom;
    for &(case, env) in LAUNCH_CASES {
        launch_case(case, env, workspace.clone());
    }
}

fn launch_case(case: &str, env: Env, workspace: ui_state::Workspace) {
    let (mut app, _, _, _) = test_app_with_workspace_and_launch(
        workspace,
        AppLaunch {
            toolrail: quantick_ui_model::tool_rail::launch_env::RailLaunch::capture(fixed_env(env)),
            ..Default::default()
        },
    );

    let mut tool = "pointer";
    let mut magnet = false;
    let mut favorites = vec!["measure"];
    let mut dock = crate::toolrail::ToolboxDock::Bottom;
    let mut target = None;
    let mut flyout = None;
    let mut staged = false;
    match case {
        "valid" => {
            tool = "horizontal-line";
            magnet = true;
            favorites = vec!["measure", "horizontal-line"];
            dock = crate::toolrail::ToolboxDock::Top;
            target = Some(42.5);
            flyout = Some("lines");
            staged = true;
        }
        "favorites-unknown" => {
            favorites.clear();
            staged = true;
        }
        "scroll-end" => target = Some(f32::INFINITY),
        other => panic!("unregistered launch case {other}"),
    }
    assert_eq!(app.surfaces.toolrail.tool().id(), tool);
    assert_eq!(app.surfaces.toolrail.magnet(), magnet);
    assert_eq!(app.workspace_state().starred_tool_ids(), favorites);
    assert_eq!(app.surfaces.toolrail.dock(), dock);
    assert_eq!(
        app.surfaces.toolrail.launch_pending_for_test(),
        (target, flyout)
    );
    assert_eq!(
        app.runtime.workspace.files.session().favorites_are_staged(),
        staged
    );

    let ctx = egui::Context::default();
    if case.starts_with("scroll-") {
        app.surfaces
            .toolrail
            .launch_draw_for_test(&ctx, egui::vec2(560.0, 900.0));
        let (scrolling, offset, _) = app.surfaces.toolrail.launch_rendered_for_test();
        assert!(
            scrolling,
            "the actual renderer must exercise its scroll band"
        );
        assert!(offset.is_finite());
        assert!(offset > 0.0, "end reaches a real finite far edge");
        assert_eq!(app.surfaces.toolrail.launch_pending_for_test().0, None);
        app.surfaces
            .toolrail
            .launch_draw_for_test(&ctx, egui::vec2(560.0, 900.0));
        assert_eq!(app.surfaces.toolrail.launch_rendered_for_test().1, offset);
    } else {
        app.surfaces
            .toolrail
            .launch_draw_for_test(&ctx, egui::vec2(2000.0, 2000.0));
        if case == "valid" {
            assert_eq!(app.surfaces.toolrail.launch_pending_for_test().1, None);
            assert_eq!(
                app.surfaces.toolrail.launch_rendered_for_test().2,
                Some("lines")
            );
        }
    }
    let path = scratch_ui_state(&format!("launch-favorites-{case}"));
    app.runtime.workspace.files.set_ui_state_path(path.clone());
    app.surfaces.toolrail.toggle_favorite(starrable_tool());
    run_frame(&mut app, &ctx);
    assert_eq!(path.exists(), !staged, "only ordinary stars reach disk");
    if path.exists() {
        assert_eq!(
            ui_state::load(&path).favorite_tools,
            app.workspace_state().starred_tool_ids()
        );
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn draft_uses_the_tool_selected_during_construction() {
    const ENV: Env = &[
        ("QUANTICK_DRAWING_TOOL", "parallel-channel"),
        ("QUANTICK_DRAWING_DRAFT", "2"),
    ];
    let launch = AppLaunch {
        toolrail: quantick_ui_model::tool_rail::launch_env::RailLaunch::capture(fixed_env(ENV)),
        drawing_chrome:
            quantick_ui_model::drawing_chrome::scenario::launch_env::DrawingChromeLaunch::capture(
                fixed_env(ENV),
            ),
        ..Default::default()
    };
    let (mut app, _commands) = app_with_history_and_launch(200, launch);
    assert_eq!(app.surfaces.toolrail.tool().id(), "parallel-channel");
    app.active_tab_mut().flow_pane.frame.chart_area = Some(egui::Rect::from_min_size(
        egui::pos2(100.0, 100.0),
        egui::vec2(800.0, 400.0),
    ));
    app.active_tab_mut().flow_pane.frame.auto_range = Some((90.0, 110.0));
    {
        let o = crate::app::GatewayPort::workspace_calls(&mut app).bound();
        crate::app::demo_hooks::apply_drawing_draft(o.runtime, o.surfaces)
    };
    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.drawings.draft_len(), 2);
    let points = &pane.drawings.draft().unwrap().points;
    assert_eq!(points[0], ChartPoint::at_time(141.5, 99.4, Some(15_200)));
    assert_eq!(points[1], ChartPoint::at_time(168.5, 100.6, Some(17_900)));
    assert!(
        app.surfaces
            .drawing_chrome
            .demos()
            .draft_requested()
            .is_none()
    );
}
