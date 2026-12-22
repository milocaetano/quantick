//! The indicator paths that stay in the window: the control plane's script
//! owner and the canvas menu's frame. The mirror over the panes is
//! `quantick_ui_model::tab_layout`'s, tested there.
use super::*;
use crate::panel_test_support::TestPass as _;

use quantick_workspace::layout_commit::LayoutSave;

fn assert_one_indicator_save(app: &mut QuantickApp) {
    let store = app.runtime.workspace.files.layouts_mut();
    // Worker completion may outlast the debounce; save intent has no deadline.
    assert!(store.is_dirty(), "the edit leaves a pending save");
    assert_eq!(store.take_flush(), LayoutSave::Write, "one save is pending");
    assert!(!store.is_dirty(), "flushing clears the pending save");
    assert_eq!(
        store.take_flush(),
        LayoutSave::Wait,
        "the save intent is consumed exactly once"
    );
}

#[test]
fn operator_script_operations_preserve_human_mirrors_and_saved_content() {
    let (mut app, _commands) = split_state(40);
    // The hand's own add: the legend unfolds, one save, and no journal row.
    let journal = journal_kinds(&app);
    app.runtime.workspace.files.layouts_mut().take_flush();
    app.focused_pane_mut().legend_collapsed = true;
    app.apply_toolbar_action(ToolbarAction::AddScriptIndicator(0));
    assert!(!app.focused_pane().legend_collapsed);
    settle_indicators(&mut app);
    assert_eq!(journal_kinds(&app), journal);
    let saved = app.runtime.layout_state().layouts().clone();
    let human_targets = app.runtime.indicators.registry.slot_kinds().to_vec();
    assert_one_indicator_save(&mut app);
    let attached = app
        .run_agent_action(
            "indicator.script.attach",
            serde_json::json!({
                "name": "overlay", "source": "//@version=5\nindicator(\"overlay\")\nplot(close)\n"
            }),
        )
        .unwrap();
    settle_indicators(&mut app);
    assert_one_indicator_save(&mut app);
    assert_eq!(
        *app.runtime.layout_state().layouts(),
        saved,
        "operator source never enters saved layouts"
    );
    assert_eq!(
        app.runtime.indicators.registry.slot_kinds().len(),
        human_targets.len() + 1
    );
    // The picker's eye stays on the window's path; its remove is the detach.
    let slot = attached["slot_id"].as_str().unwrap().parse().unwrap();
    app.apply_toolbar_action(ToolbarAction::ToggleIndicatorHidden(slot));
    let views = app.active_tab().focused_pane().indicators.all();
    assert!(views.iter().any(|view| view.slot.0 == slot && view.hidden));
    app.apply_toolbar_action(ToolbarAction::RemoveIndicator(slot));
    settle_indicators(&mut app);
    assert_one_indicator_save(&mut app);
    assert_eq!(app.runtime.indicators.registry.slot_kinds(), human_targets);
    assert_eq!(*app.runtime.layout_state().layouts(), saved);
    let refused = app
        .run_agent_action(
            "indicator.script.detach",
            serde_json::json!({
                "slot_id": human_targets[0].0.slot.0.to_string()
            }),
        )
        .unwrap_err();
    assert_eq!(
        refused.code.as_str(),
        quantick_control::error::codes::PERMISSION_DENIED
    );
    let save = app.runtime.workspace.files.layouts_mut().take_flush();
    assert_eq!(save, LayoutSave::Wait);
    assert_eq!(app.runtime.indicators.registry.slot_kinds(), human_targets);
    assert_eq!(*app.runtime.layout_state().layouts(), saved);
}

#[test]
fn invalid_control_script_leaves_both_panes_layout_and_save_intent_unchanged() {
    let (mut app, _commands) = split_state(40);
    app.apply_toolbar_action(ToolbarAction::AddScriptIndicator(0));
    settle_indicators(&mut app);
    let before = app.runtime.layout_state().layouts().clone();
    let slots = app.runtime.indicators.registry.slot_kinds().to_vec();
    let owners = app.runtime.indicators.registry.operator_slots().clone();
    app.runtime.workspace.files.layouts_mut().take_flush();
    let input = serde_json::json!({
        "name": "broken", "source": "//@version=5\nindicator(\"broken\")\nplot(\n"
    });
    for human in [true, false] {
        let result = if human {
            app.control_action(
                "indicator.script.attach",
                1,
                quantick_control_wire::local_invoke::ActionOrigin::Human,
                input.clone(),
            )
        } else {
            app.run_agent_action("indicator.script.attach", input.clone())
        };
        assert_eq!(
            result.unwrap_err().code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST
        );
        settle_indicators(&mut app);
        assert_eq!(*app.runtime.layout_state().layouts(), before);
        assert_eq!(app.runtime.indicators.registry.slot_kinds(), slots);
        assert_eq!(*app.runtime.indicators.registry.operator_slots(), owners);
        let save = app.runtime.workspace.files.layouts_mut().take_flush();
        assert_eq!(save, LayoutSave::Wait);
        for side in [PaneSide::Flow, PaneSide::Time(0)] {
            assert_eq!(app.active_tab().pane(side).indicators.all().len(), 1);
        }
    }
}

/// The canvas menu's hide is the legend eye's hide: the layout entry records
/// it and every other pane on that layout follows.
#[test]
fn canvas_menu_hide_mirrors_two_panes_and_records_the_layout_entry() {
    let (mut h, _commands) = split_harness(40);
    let app = h.state_mut();
    let tab = app.runtime.tabs.active_id();
    assert_eq!(
        app.runtime.layout_state().pane_layout(tab, PaneSide::Flow),
        app.runtime
            .layout_state()
            .pane_layout(tab, PaneSide::Time(0))
    );
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(app);
    app.runtime.workspace.files.layouts_mut().take_flush();
    let slot = app.active_tab().flow_pane.indicators.all()[0].slot;
    with_flow_pane(app, |pane, chrome| {
        pane.apply_menu_intent(
            quantick_chart_interaction::pane::MenuIntent::ToggleIndicatorHidden(slot.0),
            chrome,
        );
    });
    h.step();
    let app = h.state_mut();
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        let views = app.active_tab().pane(side).indicators.all();
        assert!(views[0].hidden, "{side:?} hides with the menu's pane");
    }
    assert!(
        pane_set(app, PaneSide::Flow)[0].hidden,
        "the layout entry says hidden"
    );
    assert_one_indicator_save(app);
}

/// A hide asked on the tab another window shows is applied in that window's
/// own frame, though the main window's active tab is another.
#[test]
fn a_canvas_menu_hide_on_another_windows_tab_is_applied_in_its_frame() {
    use quantick_workspace::arrangement::{TabId, windows::TransferTarget};
    let (mut h, _commands) = split_harness(40);
    let app = h.state_mut();
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(app);
    let slot = app.active_tab().flow_pane.indicators.all()[0].slot;
    let first = app.runtime.tabs.active_id();
    adopt_second_tab(app, "ETHUSDT");
    h.step();
    // Raw passes from here on: no harness step may follow, its input is stale.
    let (ctx, app) = (h.ctx.clone(), h.state_mut());
    let child = (app.runtime.tabs)
        .transfer_tab(TabId(first), TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    let hide = quantick_chart_interaction::pane_ask::PaneAsk::HideIndicator(slot.0);
    let tab = app.runtime.tabs.by_id_mut(first).expect("the moved tab");
    tab.flow_pane.model.ask(hide);
    let viewport = super::super::native_windows::viewport(child);
    let mut input = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TEST_WINDOW)),
        ..Default::default()
    };
    input
        .viewports
        .entry(viewport)
        .or_default()
        .native_pixels_per_point = Some(1.0);
    let now = frame_instant(&ctx);
    let _ = ctx.test_pass(input, |ctx| {
        ctx.root_ui(|ui| super::super::native_windows::paint(app, ui, child, now))
    });
    let tab = app.runtime.tabs.by_id_mut(first).expect("the moved tab");
    assert!(
        tab.flow_pane.indicators.all()[0].hidden,
        "hidden in its window"
    );
    assert!(tab.flow_pane.model.asks.is_empty(), "taken once");
}
