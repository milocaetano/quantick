//! The toolrail magnet through the control plane: a named call sets it, the
//! scene reads it back, and both go through the rail's own state.
use super::*;

const CAPABILITY: &str = "annotate.magnet.set";

fn magnet_control(
    app: &QuantickApp,
) -> quantick_control_handlers::wire::scene::SceneControlSnapshot {
    crate::control::scene_snapshot(app)
        .controls
        .into_iter()
        .find(|control| control.control_id == "tool_rail.toggle.magnet")
        .expect("the scene lists the magnet beside the rail")
}

const OBJECT_CAPABILITY: &str = "annotate.drawing_magnet.set";
const SCOPE_CAPABILITY: &str = "annotate.drawing_scope.set";

/// The `analysis.drawings` scope as a client reads it.
fn read_drawings(app: &mut QuantickApp, client: &mut LocalClient) -> Value {
    let read = json!({"scopes":["analysis.drawings"]});
    let (response, _) = unkeyed_call(app, client, "snapshot.read", read);
    success_result(&response)["scopes"]["analysis.drawings"]["value"].clone()
}

/// The harness form of `enable_test_gateway`, at queue capacity 4.
fn gateway_on(h: &mut AppHarness, name: &str) -> std::path::PathBuf {
    let (directory, ctx) = (gateway_test_directory(name), h.ctx.clone());
    access_of(h).enable_for_test(&ctx, directory.clone(), 4);
    let published = |access: &ControlAccess| access.descriptor_path_for_test().is_some();
    frames_until(h, "publish discovery", published);
    directory
}

/// The harness form of `close_test_gateway`.
fn gateway_off(h: &mut AppHarness, directory: &std::path::Path) {
    access_of(h).disable_for_test();
    frames_until(h, "stop cleanly", ControlAccess::is_disabled_for_test);
    std::fs::remove_dir_all(directory).ok();
}

fn access_of(h: &mut AppHarness) -> &mut ControlAccess {
    let access = h.state_mut().control.control_access.as_mut();
    access.expect("control access is installed")
}

/// Frames, paced, until the gateway has done `what`.
fn frames_until(h: &mut AppHarness, what: &str, done: impl Fn(&ControlAccess) -> bool) {
    let deadline = Instant::now() + GATEWAY_TEST_WAIT;
    loop {
        h.step();
        if done(access_of(h)) {
            return;
        }
        let wait = GATEWAY_TEST_WAIT;
        assert!(
            Instant::now() < deadline,
            "gateway did not {what} within {wait:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The magnet and scope calls through the window's adapter reach their
/// owners: the rail's switch, which the scene and the drawings scope read
/// back with the rail shown or hidden; and one drawing on the addressed pane,
/// its own magnet, its scope shared on the layout that pane shows, and its
/// scope pinned to the bars that pane is cut to. What
/// each call decides is proven on the fake window in
/// `quantick-control-handlers`.
#[test]
fn the_magnet_and_scope_calls_reach_the_rail_and_the_addressed_drawing() {
    let mut h = app_harness(app_with_history(20).0, TEST_WINDOW);
    let control = magnet_control(h.state());
    assert!(!control.selected, "the magnet opens off");
    assert_eq!(control.capability_id.as_deref(), Some(CAPABILITY));
    let index = place_drawing(&mut h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);
    let pane = h.state().active_tab().drawing_pane();
    let (drawing_id, pane_id) = (pane.drawings.items()[index].id, pane.id);
    let drawn_at = *pane.series.state.spec();
    grant_annotate_for_test(h.state_mut(), "all-reads,cockpit,cockpit.layout");
    let directory = gateway_on(&mut h, "drawing-magnet-wiring");
    let mut client = cockpit_client(&directory);

    let app = h.state_mut();
    let (on, _) = unkeyed_call(app, &mut client, CAPABILITY, json!({"enabled": true}));
    success_result(&on);
    assert!(app.surfaces.toolrail.magnet());
    h.step();
    let app = h.state_mut();
    assert!(magnet_control(app).selected, "the scene reads it on");
    assert_eq!(read_drawings(app, &mut client)["magnet"], json!(true));
    app.surfaces.toolrail.set_visible(false);
    h.step();
    let app = h.state_mut();
    assert!(
        crate::control::scene_snapshot(app)
            .controls
            .iter()
            .all(|control| control.control_id != "tool_rail.toggle.magnet"),
        "a hidden rail lists no magnet control"
    );
    let off = json!({"enabled": false});
    let (off, _) = unkeyed_call(app, &mut client, CAPABILITY, off);
    success_result(&off);
    assert!(
        !app.surfaces.toolrail.magnet(),
        "a hidden rail still switches"
    );
    assert_eq!(read_drawings(app, &mut client)["magnet"], json!(false));

    let address = json!({
        "tab_id": app.runtime.tabs.active_id().to_string(),
        "pane_id": pane_id.to_string(),
        "drawing_id": drawing_id.0.to_string(),
    });
    let mut own = address.clone();
    own["enabled"] = json!(true);
    let (own, _) = unkeyed_call(app, &mut client, OBJECT_CAPABILITY, own);
    success_result(&own);
    let drawing = |app: &QuantickApp| {
        let drawings = &app.active_tab().drawing_pane().drawings;
        drawings.items()[drawings.index_of(drawing_id).unwrap()].clone()
    };
    assert!(drawing(app).magnet);
    assert!(
        !app.surfaces.toolrail.magnet(),
        "the rail's is another switch"
    );
    let listed = read_drawings(app, &mut client)["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|tab| tab["panes"].as_array().unwrap().clone())
        .flat_map(|pane| pane["drawings"].as_array().unwrap().clone())
        .find(|row| row["drawing_id"] == address["drawing_id"])
        .expect("the drawings scope lists the object");
    assert_eq!(listed["magnet"], json!(true));

    let mut wide = address.clone();
    wide["scope"] = json!("all_charts");
    wide["all_windows"] = json!(true);
    let (shared, _) = unkeyed_call(app, &mut client, SCOPE_CAPABILITY, wide);
    let shared = success_result(&shared);
    assert_eq!(shared["all_windows"], json!(true));
    let layout = app.runtime.layout_state().focused_pane_layout();
    assert_eq!(
        shared["layout_id"],
        json!(layout.0.to_string()),
        "the pane's own layout"
    );

    let mut scope = address;
    scope["scope"] = json!("this_chart");
    let (scoped, _) = unkeyed_call(app, &mut client, SCOPE_CAPABILITY, scope);
    assert_eq!(
        success_result(&scoped)["pinned_bars"],
        json!(drawn_at.to_config_string()),
        "pinned to the bars the pane is cut to"
    );
    assert_eq!(
        drawing(app).scope,
        quantick_chart_interaction::drawing_model::DrawingScope::ThisChart
    );
    gateway_off(&mut h, &directory);
}

/// The journal's events of `kind`, oldest first.
fn magnet_events(
    app: &QuantickApp,
    kind: &str,
) -> Vec<quantick_control_host::journal::SemanticEvent> {
    let access = app.control.control_access.as_ref().unwrap();
    let events = access.journal().read(1, 256, 1 << 20).events;
    events
        .into_iter()
        .filter(|event| event.kind.as_str() == kind)
        .collect()
}

/// A hand on the rail leaves the same journal event a script does.
#[test]
fn a_hand_flip_of_the_magnet_journals_like_the_call() {
    let mut h = app_harness(app_with_history(20).0, TEST_WINDOW);
    let directory = gateway_on(&mut h, "drawing-magnet-hand");
    h.step();
    let button = h.state().surfaces.toolrail.magnet_button_rect();
    click_at(&mut h, button.expect("the magnet button rendered").center());
    h.step();
    assert!(
        h.state().surfaces.toolrail.magnet(),
        "the click turned it on"
    );
    let events = magnet_events(h.state(), "annotate.magnet.changed");
    let [event] = events.as_slice() else {
        panic!("one flip, one event: {events:?}");
    };
    assert_eq!(event.payload["drawing_magnet"]["enabled"], true);
    gateway_off(&mut h, &directory);
}

/// Click the context bar's magnet slot on a fresh horizontal line and
/// prove the flip landed as one undo step; answers the drawing's index.
fn hand_flip_own_magnet(h: &mut AppHarness) -> usize {
    let index = place_drawing(h, "horizontal-line", &[egui::pos2(700.0, 300.0)]);
    h.step();
    let slot = h
        .state()
        .surfaces
        .drawing_chrome
        .context_bar()
        .magnet_rect();
    let slot = slot.expect("a pointer-anchored drawing renders the magnet slot");
    click_at(h, slot.center());
    h.step();
    index
}

fn own_magnet_at(app: &QuantickApp, index: usize) -> bool {
    app.active_tab().drawing_pane().drawings.items()[index].magnet
}

/// A hand on the context bar's magnet slot leaves the same journal event a
/// script does, and the flip stays one undo step.
#[test]
fn a_hand_flip_of_a_drawings_own_magnet_journals_like_the_call() {
    let mut h = app_harness(app_with_history(20).0, TEST_WINDOW);
    let directory = gateway_on(&mut h, "drawing-object-magnet-hand");
    let index = hand_flip_own_magnet(&mut h);
    let app = h.state_mut();
    assert!(own_magnet_at(app, index), "the click turned it on");
    assert!(
        !app.surfaces.toolrail.magnet(),
        "the rail's magnet never moves"
    );
    let events = magnet_events(app, "annotate.drawing_magnet.changed");
    let [event] = events.as_slice() else {
        panic!("one flip, one event: {events:?}");
    };
    assert_eq!(event.payload["drawing_magnet"]["enabled"], true);
    assert_eq!(
        event.actor.as_ref().map(|actor| actor.kind),
        Some(quantick_control::wire::ActorKind::HumanUi),
        "the trader's own hand"
    );
    assert!(
        app.drawing_pane_mut().drawings.undo(),
        "the flip is one undo step"
    );
    assert!(!own_magnet_at(app, index), "undo takes it back");
    gateway_off(&mut h, &directory);
}

/// The default build has no control access: the hand's flip still lands,
/// as one undo step, with nothing to journal.
#[test]
fn a_hand_flip_of_a_drawings_own_magnet_lands_without_a_gateway() {
    let (mut app, _commands) = app_with_history(20);
    app.control.control_access = None;
    let mut h = app_harness(app, TEST_WINDOW);
    let index = hand_flip_own_magnet(&mut h);
    let app = h.state_mut();
    assert!(own_magnet_at(app, index), "the click turned it on");
    assert!(
        !app.surfaces.toolrail.magnet(),
        "the rail's magnet never moves"
    );
    assert!(
        app.drawing_pane_mut().drawings.undo(),
        "the flip is one undo step"
    );
    assert!(!own_magnet_at(app, index), "undo takes it back");
}
