//! `home.show` and `home.leave` over the control plane.
use super::*;

/// Each call refuses an observer and a stray field, repeats without a change,
/// and the scene reads the surface back: home hides the market's panes and
/// leaving brings them back, on the same tab.
#[test]
fn home_show_and_leave_are_authorized_idempotent_and_read_back() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    let identity = app.runtime.tabs.active_id();
    run_frame(&mut app, &ctx);
    let directory = open_cockpit_gateway(&mut app, &ctx, "home-control");
    let mut observer = connect(&directory, &options("observer", &[]));
    let mut client = cockpit_client(&directory);
    let canvas = format!("pane.{}.canvas", app.active_tab().flow_pane.id);
    for (capability, surface, home) in
        [("home.show", "home", true), ("home.leave", "market", false)]
    {
        let (denied, _) = unkeyed_call(&mut app, &mut observer, capability, json!({}));
        assert!(matches!(denied.outcome, ResponseOutcome::Failure { .. }));
        assert_eq!(
            app.chrome.title_bar.surface.is_home(),
            !home,
            "an observer cannot move the window"
        );
        let payload = json!({"tab_id": "1"});
        let (extra, _) = unkeyed_call(&mut app, &mut client, capability, payload);
        assert!(matches!(extra.outcome, ResponseOutcome::Failure { .. }));

        for _ in 0..2 {
            let (answer, _) = unkeyed_call(&mut app, &mut client, capability, json!({}));
            assert_eq!(success_result(&answer)["active_surface"], surface);
            assert_eq!(app.chrome.title_bar.surface.is_home(), home);
            run_frame(&mut app, &ctx);
            let scene = observer_scene(&app);
            assert_eq!(scene["active_surface"], surface);
            let panes = scene_control_ids(&scene).contains(&canvas);
            assert_eq!(panes, !home, "{capability}: the market's panes");
            let button = scene_control(&scene, "tab_strip.home");
            assert_eq!(button["selected"], home, "{capability}");
            if home {
                assert_eq!(button["capability_id"], capability);
                assert!(!button["bounds"].is_null());
            }
        }
    }
    assert_eq!(app.runtime.tabs.active_id(), identity);
    assert_eq!(app.runtime.tabs.len(), 1);
    disable_test_gateway(&mut app, &ctx);
}

/// The replay page lives in the drawer, which Home does not draw: every way of
/// opening it brings the market back first.
#[test]
fn opening_the_replay_page_from_home_shows_it_beside_the_market() {
    let ctx = egui::Context::default();
    let (mut app, _, _, _) = test_app();
    run_frame(&mut app, &ctx);
    quantick_control_handlers::home_tab::show_home(app.as_window());
    run_frame(&mut app, &ctx);
    let open = quantick_session::window_act::WindowAct::Open(
        quantick_control_wire::windows::REPLAY_BROWSER,
    );
    quantick_shell_runtime::hand_calls::window_act(app.as_window(), open).expect("opens");
    run_frame(&mut app, &ctx);
    assert!(!app.chrome.title_bar.surface.is_home());
    assert_eq!(
        app.surfaces.dock.tab(),
        Some(quantick_workspace::dock::DockTab::Session)
    );
}
