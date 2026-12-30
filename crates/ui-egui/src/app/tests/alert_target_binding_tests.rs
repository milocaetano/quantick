use super::*;
use quantick_control_handlers::alerts::AlertDefinitionsPort;
use quantick_control_wire::alerts::DrawingSelector;

fn legacy(app: &mut QuantickApp) -> DrawingSelector {
    run_frame(app, &egui::Context::default());
    app.layout_adapter().ops().seed_new();
    let tab_id = app.runtime.tabs.active_id();
    let pane = app
        .runtime
        .tabs
        .by_id_mut(tab_id)
        .unwrap()
        .focused_pane_mut();
    let tool = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .unwrap();
    assert!(pane.drawings.place(
        tool,
        quantick_drawings::ChartPoint::at_time(0.0, 10.0, Some(1000))
    ));
    DrawingSelector {
        tab_id,
        pane_id: pane.id,
        drawing_id: pane.drawings.items()[0].id.0,
    }
}

#[test]
fn alert_target_binding_bridge() {
    let (mut app, ..) = test_app();
    let selector = legacy(&mut app);
    // `legacy` runs the frame that follows the `+`.
    let _other_channels = adopt_second_tab(&mut app, "OTHERUSDT");
    let other_selector = legacy(&mut app);
    assert_eq!(selector.drawing_id, other_selector.drawing_id);
    let other_target = app.owners().alert_resolve_target(other_selector).unwrap();
    let target = app.layout_adapter().resolve_alert_target(selector).unwrap();
    assert_ne!(target, other_target);
    assert_eq!(
        app.owners().alert_resolve_target(selector),
        Ok(target.clone())
    );
    let path = app.layout_adapter().store.market().path().to_owned();
    let contents = std::fs::read_to_string(path).unwrap();
    assert!(contents.contains(&target.incarnation));
}

/// `anchors` placed as `tool`, selected under the pointer tool, two frames
/// later; answers its index and where its alarm button sits.
fn selected_with_alert(
    h: &mut AppHarness,
    tool: &str,
    anchors: &[egui::Pos2],
    bar_at: Option<egui::Pos2>,
) -> (usize, Option<egui::Pos2>) {
    let index = place_drawing(h, tool, anchors);
    let app = h.state_mut();
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(Some(index));
    if let Some(at) = bar_at {
        app.surfaces.drawing_chrome.context_bar_mut().set_manual(at);
    }
    h.run_steps(2);
    (index, painted_text_center(h.output(), ALARM))
}

#[test]
fn alert_target_binding_bottom_edge_button_commits_selected_rectangle() {
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    let rectangle = [egui::pos2(500.0, 300.0), egui::pos2(650.0, 420.0)];
    let bottom = Some(egui::pos2(500.0, 10000.0));
    let (index, button) = selected_with_alert(&mut h, "rectangle", &rectangle, bottom);
    let button = button.expect("visible alert action");
    let chart = h
        .state()
        .active_tab()
        .drawing_pane()
        .frame
        .chart_area
        .unwrap()
        .egui();
    assert!(
        chart.contains(button),
        "bottom-edge action remains inside its chart: {button:?}"
    );
    click_at(&mut h, button);
    let app = h.state_mut();
    let target = app.active_tab().drawing_pane().drawings.items()[index]
        .durable_identity
        .clone()
        .expect("click promoted selected target");
    let contents = std::fs::read_to_string(app.layout_adapter().store.market().path()).unwrap();
    assert!(contents.contains(&target.incarnation));
}

#[test]
fn alert_target_binding_offers_every_straight_line() {
    for (tool, anchors) in [
        ("horizontal-line", &[egui::pos2(560.0, 320.0)][..]),
        (
            "ray",
            &[egui::pos2(500.0, 300.0), egui::pos2(650.0, 360.0)][..],
        ),
    ] {
        let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
        let (index, button) = selected_with_alert(&mut h, tool, anchors, None);
        let button = button.unwrap_or_else(|| panic!("{tool}: selected line offers an alert"));
        click_at(&mut h, button);
        h.step();
        let app = h.state();
        let pane = app.active_tab().drawing_pane();
        let target = pane.drawings.items()[index]
            .durable_identity
            .clone()
            .unwrap_or_else(|| panic!("{tool}: click promoted the target"));
        let choices = quantick_shell_runtime::alerts_host::context(
            app.active_tab(),
            pane,
            app.runtime.tabs.active_id(),
            0,
        )
        .drawings;
        let choice = choices
            .iter()
            .find(|choice| choice.target.as_ref() == Some(&target))
            .unwrap_or_else(|| panic!("{tool}: editor lists the line"));
        assert_eq!(choice.kind, quantick_alerts::TargetKind::Line, "{tool}");
    }
}

/// The mark needs no selection, and follows the alert and the drawing's
/// visibility.
#[test]
fn alert_target_binding_marks_an_unselected_drawing() {
    use super::alerts_native_tests::{command, spec};
    let mut h = app_harness(app_with_history(200).0, TEST_WINDOW);
    let index = place_drawing(&mut h, "horizontal-line", &[egui::pos2(560.0, 320.0)]);
    let app = h.state_mut();
    app.surfaces.toolrail.arm(Tool::Pointer);
    app.drawing_pane_mut().drawings.select(None);
    h.run_steps(2);
    assert_eq!(painted_text_center(h.output(), ALARM), None, "no alert");
    let app = h.state_mut();
    let selector = DrawingSelector {
        tab_id: app.runtime.tabs.active_id(),
        pane_id: app.active_tab().drawing_pane().id,
        drawing_id: app.active_tab().drawing_pane().drawings.items()[index].id.0,
    };
    let target = app.owners().alert_resolve_target(selector).unwrap();
    let mut rule = spec(app);
    rule.conditions[0].target = quantick_alerts::TargetRef::Drawing(target);
    rule.conditions[0].operator = quantick_alerts::Operator::Crossing;
    command(app, quantick_alerts::AlertCommand::Create(rule)).unwrap();
    h.run_steps(2);
    assert!(painted_text_center(h.output(), ALARM).is_some(), "alerted");
    h.state_mut()
        .drawing_pane_mut()
        .drawings
        .set_all_hidden(true);
    h.run_steps(2);
    assert_eq!(painted_text_center(h.output(), ALARM), None, "hidden");
}
