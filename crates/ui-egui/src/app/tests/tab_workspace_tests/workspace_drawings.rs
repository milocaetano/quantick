use super::*;

#[test]
fn opening_drawing_ownership_keeps_the_annotation_hook_pending_until_adoption() {
    let launch = AppLaunch {
        control: super::super::control_host::ControlLaunch::capture(fixed_env(&[(
            "QUANTICK_CONTROL_ANNOTATE",
            "owned after arrival",
        )])),
        ..Default::default()
    };
    let (mut app, _commands) = app_with_history_and_launch(8, launch);
    let tab = app.runtime.tabs.active_id();
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    app.active_tab_mut().focus = PaneSide::Flow;
    frames(&mut app, 1);
    assert_eq!(
        app.active_tab().time_panes.len(),
        1,
        "one pane arrives per frame"
    );
    assert!(app.book().tab_state(tab).is_none());
    assert_eq!(
        app.control.scenarios.pending().annotation,
        Some("owned after arrival"),
        "the hook must wait for authoritative drawing ownership",
    );
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    frames(&mut app, 4);
    assert!(app.control.scenarios.pending().annotation.is_none());
    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.drawings.items().len(), 1);
    let key = pane.layout.drawings_key.clone().unwrap();
    let book = app.book();
    let owner = book.tab_state(tab).unwrap().workspace;
    assert_ne!(owner, "Default");
    assert_eq!(
        key.scope.unwrap().workspace,
        book.workspace_id(owner).unwrap()
    );
    app.layout_adapter().flush_layouts();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.pane_drawings(&key, "tick:1").len(), 1);
    assert!(saved.keys().all(|held| held.scope == key.scope));
}

#[test]
fn opening_drawing_ownership_refuses_preferences_until_adoption_without_changing_default() {
    let (mut app, _commands) = app_with_history(8);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    frames(&mut app, 1);
    let tab = app.runtime.tabs.active_id();
    let pane = app.active_tab().flow_pane.id;
    assert!(app.book().tab_state(tab).is_none());
    for on in [None, Some(false)] {
        let mut input =
            serde_json::json!({ "tab_id": tab.to_string(), "pane_id": pane.to_string() });
        if let Some(on) = on {
            input["on"] = on.into();
        }
        let error = app
            .control_action(
                "chart.drawings.autosave.set",
                1,
                quantick_control_wire::local_invoke::ActionOrigin::Human,
                input,
            )
            .expect_err("an arriving pane has no drawing owner yet");
        assert!(error.retryable);
    }
    app.active_tab_mut().focus = PaneSide::Flow;
    let error = app.control_action(
        "annotate.label.create",
        1,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({ "anchors": [{"time_unix_ms": 1500, "price": "100.5"}], "text": "too early" }),
    ).expect_err("annotation creation also waits for the adopted owner");
    assert!(error.retryable);
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    frames(&mut app, 4);
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    let default = key
        .clone()
        .in_scope(quantick_workspace::market_settings::DrawingScope {
            workspace: app.book().workspace_id("Default").unwrap(),
            layout: key.scope.unwrap().layout,
        });
    assert_ne!(key.scope, default.scope);
    assert!(
        app.runtime
            .workspace
            .files
            .layouts()
            .market()
            .drawing_autosave(&default)
    );
    app.control_action(
        "chart.drawings.autosave.set",
        1,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({ "tab_id": tab.to_string(), "pane_id": pane.to_string(), "on": false }),
    )
    .unwrap();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert!(!saved.drawing_autosave(&key));
    assert!(saved.drawing_autosave(&default));
}

#[test]
fn opening_drawing_ownership_defers_native_placement_until_adoption() {
    let (mut app, _commands) = super::bare_canvas::app_with_history(200);
    let ctx = egui::Context::default();
    let tab = app.runtime.tabs.active_id();
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    app.active_tab_mut().focus = PaneSide::Flow;
    app.surfaces
        .toolrail
        .arm(Tool::Drawing(drawing_tool("horizontal-line")));
    let position = egui::pos2(1100.0, 300.0);
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
        ],
    );
    assert!(
        app.active_tab()
            .flow_pane
            .frame
            .chart_area
            .unwrap()
            .egui()
            .contains(position)
    );
    assert!(app.book().tab_state(tab).is_none());
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    run_frame_with_events(&mut app, &ctx, vec![pointer_button(position, false)]);
    run_frame(&mut app, &ctx);
    let position = app
        .active_tab()
        .flow_pane
        .frame
        .chart_area
        .unwrap()
        .egui()
        .center();
    click_chart(&mut app, &ctx, position);
    assert_eq!(app.active_tab().flow_pane.drawings.items().len(), 1);
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    assert_ne!(
        key.scope.unwrap().workspace,
        app.book().workspace_id("Default").unwrap()
    );
    app.layout_adapter().flush_layouts();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.pane_drawings(&key, "tick:1").len(), 1);
    assert!(saved.keys().all(|held| held.scope == key.scope));
}

#[test]
fn opening_drawing_ownership_defers_native_paste_without_advancing_its_offset() {
    let (mut app, _commands) = app_with_history(8);
    let ctx = egui::Context::default();
    let tab = app.runtime.tabs.active_id();
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    app.active_tab_mut().focus = PaneSide::Flow;
    let mut source = drawings::Drawings::default();
    source.place(
        drawing_tool("horizontal-line"),
        ChartPoint::at_time(1.5, 100.5, Some(1200)),
    );
    app.surfaces
        .drawing_chrome
        .edit()
        .copy_drawing(&source.items()[0]);
    // With a non-text clipboard Windows delivers only the V release.
    run_frame_with_modifiers(
        &mut app,
        &ctx,
        vec![key_release_with(egui::Key::V, egui::Modifiers::COMMAND)],
        egui::Modifiers::COMMAND,
    );
    assert!(app.book().tab_state(tab).is_none());
    assert!(app.active_tab().flow_pane.drawings.items().is_empty());
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    run_frame_with_modifiers(
        &mut app,
        &ctx,
        vec![key_release_with(egui::Key::V, egui::Modifiers::COMMAND)],
        egui::Modifiers::COMMAND,
    );
    let pane = &app.active_tab().flow_pane;
    assert_eq!(pane.drawings.items().len(), 1);
    assert_eq!(
        pane.drawings.items()[0].points[0].bar,
        1.5 + DUPLICATE_OFFSET_BARS
    );
    let key = pane.layout.drawings_key.clone().unwrap();
    app.layout_adapter().flush_layouts();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.pane_drawings(&key, "tick:1").len(), 1);
    assert!(saved.keys().all(|held| held.scope == key.scope));
}

#[test]
fn save_as_rebinds_drawings_before_an_immediate_annotation() {
    use quantick_control_wire::local_invoke::ActionOrigin;
    use serde_json::json;

    let (mut app, _) = app_with_history(8);
    frames(&mut app, 2);
    app.active_tab_mut().focus = PaneSide::Flow;
    let tab = app.runtime.tabs.active_id();
    let old_key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    place_level(&mut app, PaneSide::Flow, 137.0);
    app.active_tab_mut().canvas.split_fraction = 0.37;
    assert!(
        app.runtime
            .workspace
            .files
            .layouts()
            .market()
            .settings()
            .pane_drawings(&old_key, "tick:1")
            .is_empty(),
        "the old owner's drawing has not reached frame maintenance",
    );
    let saved_as = app
        .control_action(
            "workspace.save_as",
            1,
            ActionOrigin::Human,
            json!({ "tab_id": tab.to_string(), "name": "Saved with drawings" }),
        )
        .unwrap();
    assert_eq!(saved_as["workspace"], "Saved with drawings");
    assert_eq!(saved_as["changed"], true);
    assert_eq!(
        app.active_tab().canvas.split_fraction,
        0.37,
        "saving under a new name preserves the current pane choices",
    );
    let new_key = old_key.clone().in_scope(
        app.book()
            .drawing_scope(tab, old_key.scope.unwrap().layout)
            .unwrap(),
    );
    assert_ne!(new_key.scope, old_key.scope);
    // A second gateway request can land before the next frame settles the tab.
    let created = app.control_action(
        "annotate.label.create", 1, ActionOrigin::Human,
        json!({ "anchors": [{ "time_unix_ms": 1500, "price": "100.5" }], "text": "new owner's note" }),
    ).expect("Save As returns with the selected workspace ready for creation");
    let annotation_id = created["annotation_id"]
        .as_str()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    frames(&mut app, 2);
    app.layout_adapter().flush_layouts();
    let document = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    let old = document.pane_drawings(&old_key, "tick:1");
    assert_eq!(
        old.len(),
        1,
        "only the pending old-owner drawing belongs here"
    );
    assert_eq!(old[0].tool, "horizontal-line");
    assert_eq!(old[0].points[0].price, 137.0);
    let new = document.pane_drawings(&new_key, "tick:1");
    assert_eq!(
        new.len(),
        1,
        "the accepted annotation stays in its new workspace"
    );
    assert_eq!(new[0].id, Some(annotation_id));
    assert_eq!(new[0].text.as_deref(), Some("new owner's note"));
    assert_eq!(app.active_tab().flow_pane.drawings.items().len(), 1);
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[0].id.0,
        annotation_id
    );
}

/// Drawing writes use the frame/close wiring even while workspace configuration waits.
#[test]
fn drawing_autosave_survives_layout_and_workspace_switches_without_save() {
    let (mut app, _commands) = split_state(200);
    app.book_mut().set_autosave(false);
    app.runtime
        .workspace
        .files
        .session_mut()
        .set_save_on_exit(false);
    let tab = app.runtime.tabs.active_id();
    let workspace = app.runtime.book().tab_row(tab).0;
    let layout = app.runtime.layout_state().pane_layout(tab, PaneSide::Flow);
    let scope = app.book().drawing_scope(tab, layout).unwrap();
    let before = app.book().unsaved_edits(tab);
    place_level(&mut app, PaneSide::Flow, 100.0);
    frames(&mut app, 2);
    assert_eq!(app.book().unsaved_edits(tab), before);
    app.active_tab_mut().focus = PaneSide::Flow;
    let other = (app.layout_adapter().create_layout(Some("Another"))).unwrap();
    frames(&mut app, 2);
    assert!(drawings_on(&app, PaneSide::Flow).is_empty());
    place_level(&mut app, PaneSide::Flow, 200.0);
    frames(&mut app, 2);
    app.layout_adapter()
        .switch_pane_layout(tab, PaneSide::Flow, layout)
        .unwrap();
    assert_eq!(drawings_on(&app, PaneSide::Flow), vec![100.0]);
    set_tab_workspace(&mut app.workspace_calls().owners(), tab, "Default").unwrap();
    assert_eq!(
        app.active_tab()
            .flow_pane
            .layout
            .drawings_key
            .as_ref()
            .unwrap()
            .scope
            .unwrap()
            .workspace,
        app.book().workspace_id("Default").unwrap(),
        "the command settles drawing ownership before returning",
    );
    assert!(drawings_on(&app, PaneSide::Flow).is_empty());
    frames(&mut app, 2);
    assert!(drawings_on(&app, PaneSide::Flow).is_empty());
    set_tab_workspace(&mut app.workspace_calls().owners(), tab, &workspace).unwrap();
    frames(&mut app, 2);
    assert_eq!(drawings_on(&app, PaneSide::Flow), vec![100.0]);
    app.layout_adapter().flush_layouts();
    let market = app
        .runtime
        .workspace
        .files
        .layouts()
        .market()
        .path()
        .to_owned();
    let document =
        quantick_stores::market_settings::parse_settings(&std::fs::read_to_string(market).unwrap())
            .unwrap();
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .as_ref()
        .unwrap();
    assert_eq!(key.scope, Some(scope));
    assert_eq!(document.drawings(key).len(), 1);
    let reopened = quantick_stores::workspaces::WorkspaceBookStore::open_at(
        app.runtime.book().path().to_owned(),
    );
    assert_eq!(
        reopened.book().workspace_id(&workspace),
        Some(scope.workspace)
    );
    app.layout_adapter()
        .switch_pane_layout(tab, PaneSide::Flow, other)
        .unwrap();
    assert_eq!(drawings_on(&app, PaneSide::Flow), vec![200.0]);
    let path = app.runtime.workspace.files.layouts().path().to_owned();
    let quantick_stores::layouts::Loaded::Book(book) = quantick_stores::layouts::load(&path) else {
        panic!("layout identities persisted")
    };
    let (mut app, _) = app_with_history(200);
    *app.runtime.workspace.files.layouts_mut() =
        quantick_stores::market_settings::open_layout_store(
            book,
            path.clone(),
            false,
            path.with_file_name("market-settings.toml"),
            std::rc::Rc::new(|_, symbol| symbol.to_owned()),
        );
    *app.store_mut() = reopened;
    frames(&mut app, 2);
    let tab = app.runtime.tabs.active_id();
    set_tab_workspace(&mut app.workspace_calls().owners(), tab, &workspace).unwrap();
    frames(&mut app, 2);
    app.layout_adapter()
        .switch_pane_layout(tab, PaneSide::Flow, layout)
        .unwrap();
    assert_eq!(drawings_on(&app, PaneSide::Flow), vec![100.0]);
}

#[test]
fn a_default_drawing_reopens_when_no_configuration_was_saved() {
    let (mut app, _) = app_with_history(200);
    let workspace_path = app.runtime.book().path().to_owned();
    let startup = quantick_stores::workspaces::load(&workspace_path).0;
    assert_eq!(startup.workspace_id("Default"), Some(1));
    assert!(!app.runtime.workspace.files.session().save_on_exit());
    assert!(!app.runtime.book().autosave());
    frames(&mut app, 2);
    let tab = app.runtime.tabs.active_id();
    set_tab_workspace(&mut app.workspace_calls().owners(), tab, "Default").unwrap();
    frames(&mut app, 2);
    place_level(&mut app, PaneSide::Flow, 137.0);
    app.layout_adapter().flush_layouts();
    assert!(!app.runtime.workspace.files.ui_state_path().exists());
    let layouts = app.runtime.workspace.files.layouts().path().to_owned();
    let market = app
        .runtime
        .workspace
        .files
        .layouts()
        .market()
        .path()
        .to_owned();
    let book = app.runtime.workspace.files.layouts().persistence_document();
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    let (mut reopened, _) = app_with_history(200);
    *reopened.runtime.workspace.files.layouts_mut() =
        quantick_stores::market_settings::open_layout_store(
            book,
            layouts,
            false,
            market,
            std::rc::Rc::new(|_, symbol| symbol.to_owned()),
        );
    *reopened.runtime.workspace.files.book_mut() =
        quantick_stores::workspaces::WorkspaceBookStore::open_at(workspace_path);
    frames(&mut reopened, 2);
    let tab = reopened.runtime.tabs.active_id();
    set_tab_workspace(&mut reopened.workspace_calls().owners(), tab, "Default").unwrap();
    frames(&mut reopened, 2);
    assert_eq!(
        reopened.active_tab().flow_pane.layout.drawings_key,
        Some(key)
    );
    assert_eq!(drawings_on(&reopened, PaneSide::Flow), vec![137.0]);
}

#[test]
fn repeated_ctrl_z_writes_each_scoped_drawing_removal_without_workspace_save() {
    let (mut app, _) = app_with_history(200);
    let ctx = egui::Context::default();
    frames(&mut app, 2);
    assert!(!app.runtime.book().autosave());
    assert!(!app.runtime.workspace.files.session().save_on_exit());
    for price in [100.0, 110.0, 120.0] {
        place_level(&mut app, PaneSide::Flow, price);
        run_frame(&mut app, &ctx);
    }
    app.layout_adapter().flush_layouts();
    let path = app
        .runtime
        .workspace
        .files
        .layouts()
        .market()
        .path()
        .to_owned();
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    assert!(key.scope.is_some());
    let saved_count = || {
        let saved = quantick_stores::market_settings::parse_settings(
            &std::fs::read_to_string(&path).unwrap(),
        )
        .unwrap();
        saved.drawings(&key).len() + saved.drawings(&key.all_timeframes_key()).len()
    };
    assert_eq!(saved_count(), 3);
    for left in [2, 1, 0] {
        run_frame_with_modifiers(
            &mut app,
            &ctx,
            vec![key_press_with(egui::Key::Z, egui::Modifiers::COMMAND)],
            egui::Modifiers::COMMAND,
        );
        run_frame_with_modifiers(
            &mut app,
            &ctx,
            vec![key_release_with(egui::Key::Z, egui::Modifiers::COMMAND)],
            egui::Modifiers::COMMAND,
        );
        app.layout_adapter().flush_layouts();
        assert_eq!(drawings_on(&app, PaneSide::Flow).len(), left);
        assert_eq!(
            saved_count(),
            left,
            "the next process reads the undo result"
        );
    }
}

/// Revert and its undo may rebuild canvas seats before the next frame can
/// collect a completed drawing from the extra pane.
#[test]
fn workspace_revert_and_undo_keep_a_pending_drawing_on_an_extra_pane() {
    let (mut app, _) = app_with_history(200);
    frames(&mut app, 2);
    let tab = app.runtime.tabs.active_id();
    app.active_tab_mut().set_layout(CanvasLayout::Single);
    frames(&mut app, 2);
    save_tab_to(&mut app.workspace_calls().owners(), tab).unwrap();
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    frames(&mut app, 5);
    app.active_tab_mut()
        .set_pane_bar_spec(2, crate::state::BarSpec::Time(1_000))
        .unwrap();
    frames(&mut app, 3);
    let side = PaneSide::Time(1);
    let key = app
        .active_tab()
        .pane(side)
        .layout
        .drawings_key
        .clone()
        .unwrap();
    place_level(&mut app, side, 137.0);
    set_scope_on(&mut app, side, DrawingScope::ThisChart);
    assert!(
        app.runtime
            .workspace
            .files
            .layouts()
            .market()
            .settings()
            .drawings(&key)
            .is_empty(),
        "the frame has not collected this drawing",
    );
    for capability in ["workspace.revert", "workspace.revert.undo"] {
        app.control_action(
            capability,
            1,
            quantick_control_wire::local_invoke::ActionOrigin::Human,
            serde_json::json!({ "tab_id": tab.to_string() }),
        )
        .unwrap();
    }
    frames(&mut app, 5);
    assert_eq!(
        app.active_tab().canvas.layout,
        CanvasLayout::TimeTimeAndFlow
    );
    assert_eq!(
        app.active_tab().pane(side).layout.drawings_key,
        Some(key.clone())
    );
    assert_eq!(drawings_on(&app, side), vec![137.0]);
    app.layout_adapter().flush_layouts();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.pane_drawings(&key, "time:1s").len(), 1);
    assert_eq!(saved.drawings(&key)[0].bars.as_deref(), Some("time:1s"));
}

/// A pending timeframe-only mark follows the held drawing key when Revert
/// lands the saved bar rule; Undo Revert brings that same key back.
#[test]
fn workspace_revert_and_undo_keep_a_pending_drawing_on_its_timeframe() {
    let (mut app, _) = split_state(200);
    let tab = app.runtime.tabs.active_id();
    let side = PaneSide::Time(0);
    app.active_tab_mut()
        .set_pane_bar_spec(1, crate::state::BarSpec::Time(1_000))
        .unwrap();
    frames(&mut app, 3);
    save_tab_to(&mut app.workspace_calls().owners(), tab).unwrap();
    let saved_key = app
        .active_tab()
        .pane(side)
        .layout
        .drawings_key
        .clone()
        .unwrap();
    app.active_tab_mut()
        .set_pane_bar_spec(1, crate::state::BarSpec::Time(2_000))
        .unwrap();
    frames(&mut app, 3);
    let edited_key = app
        .active_tab()
        .pane(side)
        .layout
        .drawings_key
        .clone()
        .unwrap();
    assert_ne!(edited_key, saved_key);
    place_level(&mut app, side, 149.0);
    set_scope_on(&mut app, side, DrawingScope::ThisChart);
    app.control_action(
        "workspace.revert",
        1,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({ "tab_id": tab.to_string() }),
    )
    .unwrap();
    frames(&mut app, 3);
    assert_eq!(
        app.active_tab().pane(side).layout.drawings_key,
        Some(saved_key.clone())
    );
    assert!(drawings_on(&app, side).is_empty());
    app.control_action(
        "workspace.revert.undo",
        1,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        serde_json::json!({ "tab_id": tab.to_string() }),
    )
    .unwrap();
    frames(&mut app, 3);
    assert_eq!(
        app.active_tab().pane(side).layout.drawings_key,
        Some(edited_key.clone())
    );
    assert_eq!(drawings_on(&app, side), vec![149.0]);
    app.layout_adapter().flush_layouts();
    let saved = quantick_stores::market_settings::parse_settings(
        &std::fs::read_to_string(app.runtime.workspace.files.layouts().market().path()).unwrap(),
    )
    .unwrap();
    assert!(saved.pane_drawings(&saved_key, "time:1s").is_empty());
    assert_eq!(saved.pane_drawings(&edited_key, "time:2s").len(), 1);
    assert_eq!(
        saved.drawings(&edited_key)[0].bars.as_deref(),
        Some("time:2s")
    );
}

/// A flow bar-size change re-cuts the series, so a saved level's bar offset
/// moves with it. That is the chart re-deriving its anchor from market time,
/// not the trader editing the drawing: nothing marks and nothing is held.
#[test]
fn a_flow_bar_size_change_never_counts_as_a_drawing_edit() {
    let (mut app, _commands) = split_state(200);
    let layouts = crate::scratch::ScratchFile::new("workspace-recut-drawing", "layouts.toml");
    app.runtime
        .workspace
        .set_layouts_path(layouts.to_path_buf());
    app.runtime.workspace.files.layouts_mut().set_blocked(false);
    (app.runtime.workspace.files.layouts_mut().market_mut()).set_blocked(false);
    frames(&mut app, 2);
    app.book_mut().set_autosave(false);
    let tab = app.runtime.tabs.active_id();
    let slot = app.active_tab().pane(PaneSide::Flow).slots() / 2;
    let flow = app.active_tab().pane(PaneSide::Flow);
    let time = flow.slot_open_time(slot).expect("bars to anchor on");
    let tool = quantick_drawings::DrawingTool::by_id("horizontal-line").expect("the tool");
    #[allow(clippy::cast_precision_loss)]
    let point = quantick_drawings::ChartPoint::at_time(slot as f32, 100.0, Some(time));
    let flow = app.active_tab_mut().pane_mut(PaneSide::Flow);
    assert!(flow.drawings.place(tool, point), "a level places");
    frames(&mut app, 2);
    save_tab_to(&mut app.workspace_calls().owners(), tab).expect("saved");
    frames(&mut app, 1);
    let held = |app: &QuantickApp| app.book().unsaved_edits(tab);
    assert_eq!(held(&app), None, "Save left nothing held");
    let wider = quantick_engine::bar_registry::BUILTIN_BARS.parse("tick:3");
    let tab_mut = app.active_tab_mut();
    assert!(
        tab_mut
            .set_pane_bar_spec(0, wider.expect("a tick bar"))
            .unwrap()
    );
    frames(&mut app, 3);
    let bars = |app: &QuantickApp| {
        let marks = app.active_tab().pane(PaneSide::Flow).drawings.items();
        marks
            .iter()
            .map(|mark| mark.points[0].bar)
            .collect::<Vec<_>>()
    };
    #[allow(clippy::cast_precision_loss)]
    let moved = bars(&app) != [slot as f32];
    assert!(moved, "the re-cut moved the bar offset: {:?}", bars(&app));
    let changes = held(&app)
        .expect("the bar change is a workspace edit")
        .changes;
    assert_eq!(
        changes,
        ["timeframe"],
        "the re-cut level is no drawing edit"
    );
    // The next real edit writes the whole pane back, the re-cut level with
    // it: only the new level is the trader's.
    place_level(&mut app, PaneSide::Flow, 101.0);
    frames(&mut app, 2);
    let changes = held(&app).expect("the timeframe is still unsaved").changes;
    assert_eq!(changes, ["timeframe"], "the re-cut level is not counted");
}
