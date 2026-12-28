//! The Strategies tab's buttons reach the session through the desk's own
//! command path. What a pause changes is `quantick_session::strategy_desk`'s,
//! tested there.

use serde_json::json;
use std::sync::{Arc, Mutex};

use super::*;
use crate::app::control_host::ControlWindow;
use quantick_session::strategy_desk::DeskState;

/// Each instance's state, in the order the tab lists them, once every
/// warm-up, run on its own thread, is in.
fn states(app: &mut QuantickApp) -> Vec<DeskState> {
    let started = std::time::Instant::now();
    loop {
        let groups = quantick_control_handlers::strategy_desk::groups(app as &mut ControlWindow);
        let rows = groups.into_iter().flat_map(|group| group.rows);
        let states: Vec<_> = rows.map(|row| row.state).collect();
        if !states.contains(&DeskState::WarmingUp) {
            return states;
        }
        assert!(started.elapsed().as_secs() < 30, "the warm-ups finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Every place `wanted` was painted, in paint order.
fn painted_at(output: &egui::FullOutput, wanted: &str) -> Vec<egui::Pos2> {
    (painted_texts_at(output).into_iter())
        .filter(|(text, _)| text == wanted)
        .map(|(_, center)| center)
        .collect()
}

#[test]
fn rail_pause_sends_the_desk_command() {
    let (mut app, _commands) = app_with_history(4);
    for _ in 0..2 {
        let input = json!({
            "script": "renko_poc_flip.js",
            "side": "buy",
            "placement": { "kind": "anywhere" },
        });
        let origin = quantick_control_wire::local_invoke::ActionOrigin::Human;
        app.control_action("strategy.script.arm", 1, origin, input)
            .expect("the bundled flip arms from the default library");
    }
    assert_eq!(states(&mut app), [DeskState::Watching, DeskState::Watching]);

    app.surfaces.dock.open_tab(crate::dock::DockTab::Strategies);
    let mut h = app_harness(app, TEST_WINDOW);
    // The asset header's pause first, then one per row.
    let pauses = painted_at(h.output(), egui_phosphor::regular::PAUSE);
    assert_eq!(pauses.len(), 3, "one asset pause and two row pauses");
    click_at(&mut h, pauses[1]);
    // The click is kept on its frame and sent at the next one's settle.
    h.step();

    assert_eq!(
        states(h.state_mut()),
        [DeskState::Paused, DeskState::Watching],
        "the first row's pause paused that instance alone, once"
    );
}

/// The gear of a lock's row opens its form; Reset and Apply take its value back.
#[test]
fn a_lock_scripts_inputs_open_from_its_row_and_apply_sets_them() {
    const FEW: &str = r#"lock("Few", {}, () => null);
        input.int("Most", 1, { key: "most", unit: "lots", looser: "up" });"#;
    let (mut app, _commands) = app_with_history(4);
    let locks = &mut app.runtime.watched_locks;
    locks.watch("few.js", FEW, false).expect("a lock");
    let input = json!({ "script": "few.js", "values": { "most": { "type": "int", "value": 7 } } });
    let origin = quantick_control_wire::local_invoke::ActionOrigin::Human;
    (app.control_action("trade.lock.script.inputs.set", 1, origin, input)).expect("sets it");
    app.surfaces.dock.open_tab(crate::dock::DockTab::Strategies);
    let mut h = app_harness(app, TEST_WINDOW);
    let row = painted_text_center(h.output(), "Few").expect("the lock's row");
    let mut gears = painted_at(h.output(), egui_phosphor::regular::GEAR);
    gears.retain(|gear| (gear.y - row.y).abs() < 6.0);
    click_at(&mut h, *gears.last().expect("its gear"));
    h.run_steps(3);
    for button in ["Reset", "Apply"] {
        let at = painted_at(h.output(), button);
        click_at(&mut h, *at.last().expect(button));
        // Sent at the next frame's settle; the window rests centred after it.
        h.run_steps(3);
    }
    assert!(painted_text_center(h.output(), "lots").is_some());
    let locks = &h.state().runtime.watched_locks;
    let kept = &locks.watch.locks()[0].inputs.common;
    assert_eq!(*kept, [quantick_chart::InputValue::Int(1)]);
}

/// The painted popup follows the real frame's speaker and TabRuntime routes.
#[test]
fn strategy_popup_host_routes_audition_refusal_and_successful_arm() {
    use quantick_ui_model::strategy_popup::{Field, Intent};
    struct RefusingSpeaker(Arc<Mutex<Vec<quantick_strategy::sound::Cue>>>);
    impl quantick_alerts::delivery::AlertSink for RefusingSpeaker {
        fn play(&mut self, cues: &[quantick_strategy::sound::Cue]) -> Result<(), &'static str> {
            self.0.lock().unwrap().extend_from_slice(cues);
            Err("fixture speaker refused")
        }
    }
    let (app, _commands) = app_with_history(30);
    let mut h = app_harness(app, TEST_WINDOW);
    let app = h.state_mut();
    let calls = Arc::new(Mutex::new(Vec::new()));
    app.audio.alerts = Box::new(RefusingSpeaker(calls.clone()));
    let rectangle = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "rectangle")
        .unwrap();
    let pane = &mut app.active_tab_mut().flow_pane;
    pane.drawings
        .place(rectangle, quantick_drawings::ChartPoint::at(0.0, 100.0));
    pane.drawings
        .place(rectangle, quantick_drawings::ChartPoint::at(60.0, 110.0));
    let drawing = pane.drawings.items()[0].id;
    pane.drawings.select(None);
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.quantity = "invalid quantity".into();
    form.alarm = true;
    let expected_cue = quantick_strategy::sound::Cue::new(
        quantick_strategy::sound::AlertSound::default(),
        form.alarm_play_secs,
    );
    app.surfaces.strategy_popup.update(Intent::Open {
        tab: app.runtime.tabs.active_id(),
        side: pane::PaneSide::Flow,
        drawing,
        form: Box::new(form),
    });
    h.run_steps(2);
    let test = painted_text_center(h.output(), "Test");
    click_at(&mut h, test.expect("audition button painted"));
    let app = h.state();
    assert_eq!(*calls.lock().unwrap(), vec![expected_cue]);
    assert_eq!(
        app.audio.alert_failure.as_deref(),
        Some("fixture speaker refused")
    );
    // Let the anchored window settle after the new error row changes its height.
    h.run_steps(2);
    let app = h.state();
    assert_eq!(
        app.surfaces
            .strategy_popup
            .model_state
            .alert_failure
            .as_deref(),
        Some("fixture speaker refused")
    );
    let arm = painted_text_center(h.output(), "Arm");
    click_at(&mut h, arm.expect("arm footer painted"));
    let app = h.state();
    let popup = app
        .surfaces
        .strategy_popup
        .model_state
        .popup()
        .expect("real arm refusal retains popup");
    assert_eq!(popup.form.quantity, "invalid quantity");
    assert!(popup.error.is_some());
    assert!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .is_none()
    );
    let popup = &mut h.state_mut().surfaces.strategy_popup;
    popup.update(Intent::Edit(Field::Text("quantity", "2".into())));
    // The host refusal also adds a row; measure the retry after it settles.
    h.run_steps(2);
    let arm = painted_text_center(h.output(), "Arm").unwrap();
    click_at(&mut h, arm);
    let app = h.state();
    assert!(
        !app.surfaces.strategy_popup.model_state.is_open(),
        "real TabRuntime success settles the dialog: {:?}",
        app.surfaces
            .strategy_popup
            .model_state
            .popup()
            .map(|popup| &popup.error)
    );
    assert!(
        app.active_tab()
            .anchors_on(crate::pane::PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .is_some()
    );
}
