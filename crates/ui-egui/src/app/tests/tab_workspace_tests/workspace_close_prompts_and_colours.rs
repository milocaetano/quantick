use super::*;

/// Two tabs on two workspaces, whatever market they show: each chip carries
/// its own workspace's colour as the resolver gives it for the theme, on the
/// symbol and in the corner of open and closed tabs alike, and the venue's
/// code from config.
#[test]
fn two_workspaces_on_one_market_wear_two_colours() {
    let (mut app, first, second, _layouts) = scratch_desk("workspace-two-colours");
    let book = app.book_mut();
    book.save_as(first, "Scalp").unwrap();
    let dark = quantick_appearance::ResolvedTheme::default();
    let chips = crate::app::title_bar::chips_of(market(&app), &[0, 1], &dark);
    assert_eq!(chips[0].workspace, "Scalp");
    assert_ne!(chips[1].workspace, "Scalp");
    let book = app.book();
    let light = quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    let lit = crate::app::title_bar::chips_of(market(&app), &[0, 1], &light);
    for (chips, theme) in [(&chips, &dark), (&lit, &light)] {
        let look = |tab| (book.tab_colour(tab)).map(|c| WorkspaceLook::of(c, theme));
        assert_eq!(chips[0].look, look(first), "{}", theme.name);
        assert_eq!(chips[1].look, look(second), "{}", theme.name);
        assert!(chips[1].look.is_some() && chips[0].look != chips[1].look);
    }
    assert_eq!(
        chips[0].venue_code,
        app.config.feed_code(&app.runtime.tabs[0].core.feed_id)
    );
}

/// Autosave off: closing a chip whose tab holds edits asks first, and Enter
/// (Save) writes the workspace to disk before the tab goes.
#[test]
fn a_strip_close_with_held_edits_asks_and_enter_saves_then_closes() {
    let (mut app, first, second, layouts) = scratch_desk("workspace-close-asks");
    let workspace = app.runtime.book().tab_row(first).0;
    edit_split(&mut app, first, 0.31);
    let index = app.runtime.tabs.position(first).expect("an open tab");
    app.apply_tab_action(crate::tabstrip::TabAction::Close(index));
    assert_eq!(
        app.runtime.tabs.len(),
        2,
        "nothing closes before the answer"
    );
    let queue = &app.chrome.window_menu.tab_workspace.close;
    let prompt = quantick_control_handlers::workspace_book::close_prompt(queue).expect("asks");
    let symbol = &app.runtime.tabs.by_id(first).expect("open").core.symbol;
    assert_eq!(prompt.title, format!("Close {symbol}"));
    let enter = prompt.enter.map(|at| prompt.buttons[at].as_str());
    assert_eq!(enter, Some(format!("Save to {workspace}").as_str()));

    let ctx = egui::Context::default();
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Enter)]);
    assert!(app.runtime.tabs.by_id(first).is_none(), "the tab closed");
    assert!(app.runtime.tabs.by_id(second).is_some());
    let path = quantick_stores::workspaces::path_beside(layouts.as_ref());
    let (on_disk, _) = quantick_stores::workspaces::load(&path);
    let saved = on_disk.recipe(&workspace).expect("the workspace on disk");
    assert_eq!(saved.split_fraction, Some(0.31));
}

/// Autosave off: the close prompt's Esc only cancels the close. The chart
/// under it keeps its selected drawing, as the Cancel button does.
#[test]
fn the_close_prompt_s_esc_leaves_the_chart_s_selection_alone() {
    let (mut app, _, _, _layouts) = scratch_desk("workspace-close-esc");
    let tab = app.runtime.tabs.active_id();
    let drawings = &mut app.active_tab_mut().flow_pane.drawings;
    drawings.place(
        drawing_tool("horizontal-line"),
        ChartPoint::at_time(1.0, 100.0, None),
    );
    drawings.select(Some(0));
    edit_split(&mut app, tab, 0.33);
    let index = app.runtime.tabs.active_index();
    app.apply_tab_action(crate::tabstrip::TabAction::Close(index));
    let ctx = egui::Context::default();
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
    let queue = &app.chrome.window_menu.tab_workspace.close;
    assert!(queue.question().is_none(), "Esc cancelled the close");
    assert!(app.runtime.tabs.by_id(tab).is_some(), "the tab stays");
    let selected = app.active_tab().flow_pane.drawings.selected();
    assert_eq!(selected, Some(0), "the drawing stays selected");
}

/// Autosave off: the window's close asks before the app exits, and Esc
/// (Cancel) keeps every tab and the app.
#[test]
fn an_exit_with_held_edits_asks_and_esc_keeps_the_app() {
    let (mut app, first, _, _layouts) = scratch_desk("workspace-exit-asks");
    edit_split(&mut app, first, 0.29);
    let ctx = egui::Context::default();
    close_requested_frame(&mut app, &ctx);
    assert!(
        app.chrome
            .window_menu
            .tab_workspace
            .close
            .question()
            .is_some()
    );
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
    let queue = &app.chrome.window_menu.tab_workspace.close;
    assert!(queue.question().is_none(), "Cancel ends the exit");
    assert_eq!(app.runtime.tabs.len(), 2);
    assert!(app.runtime.book().tab_row(first).1, "the edit stays held");
}

/// The same close from the taskbar of a minimised window, which paints
/// nothing: the window comes back to ask instead of leaving without a word.
#[test]
fn a_minimised_exit_with_held_edits_brings_the_window_back_to_ask() {
    let (mut app, first, _, _layouts) = scratch_desk("workspace-exit-asks-minimised");
    edit_split(&mut app, first, 0.29);
    let ctx = egui::Context::default();
    run_frame(&mut app, &ctx);
    let commands = hidden_tick(&mut app, &ctx, true);
    assert!(commands.contains(&egui::ViewportCommand::CancelClose));
    assert!(commands.contains(&egui::ViewportCommand::Minimized(false)));
    let queue = &app.chrome.window_menu.tab_workspace.close;
    assert!(queue.question().is_some());
}

/// A custom colour set by `workspace.colour.set` reads alike on every
/// surface: the open tab's symbol, the capsule's border and bar, the menu's
/// row and header slots, the scene, `workspace.list` and `workspace.summary`;
/// a preset paints its resolved value for the theme on the tab, the capsule
/// and a row; the open menu shows no "Colour of" section.
#[test]
fn a_colour_set_by_call_reads_alike_on_every_surface() {
    use quantick_control_wire::local_invoke::ActionOrigin;
    use quantick_stores::workspaces::WorkspaceColour;
    use serde_json::json;
    let (mut app, first, _, _layouts) = desk_of("workspace-colour-surfaces", 0);
    let call = |app: &mut QuantickApp, id: &str, input: serde_json::Value| {
        app.control_action(id, 1, ActionOrigin::Human, input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
    };
    call(&mut app, "workspace.save_as", json!({ "name": "Scalp" }));
    let wire = json!({ "custom": "#3A7BD5", "light": "#3A7BD5", "dark": "#3A7BD5" });
    let value = json!({ "name": "Scalp", "colour": "#3a7bd5" });
    let set = call(&mut app, "workspace.colour.set", value);
    assert_eq!(set["colour"], wire);
    let listed = call(&mut app, "workspace.list", json!({}));
    let rows = listed["workspaces"].as_array().unwrap();
    let scalp = rows.iter().find(|row| row["name"] == "Scalp").unwrap();
    assert_eq!(scalp["colour"], wire);

    let ctx = egui::Context::default();
    let shown = open_cell_menu(&mut app, &ctx);
    let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), egui::Modifiers::NONE);
    let custom = resolved(&ctx, WorkspaceColour::Custom([0x3A, 0x7B, 0xD5]));
    let (tab, capsule) = tab_and_capsule(&app, first);
    let in_tab = painted_in(&output, custom, tab);
    assert!(
        in_tab[2] >= 2,
        "the open tab's symbol, two strikes: {in_tab:?}"
    );
    let in_capsule = painted_in(&output, custom, capsule);
    assert!(in_capsule[1] >= 1, "the capsule's border: {in_capsule:?}");
    assert!(in_capsule[0] >= 1, "the capsule's bar: {in_capsule:?}");
    for (key, colour) in [
        ("workspace_menu.workspace.Scalp", custom),
        ("workspace_menu.current", custom),
        (
            "workspace_menu.workspace.Default",
            resolved(&ctx, WorkspaceColour::preset(4).unwrap()),
        ),
    ] {
        let row = shown.row(key).unwrap_or_else(|| panic!("{key}"));
        assert!(painted_in(&output, colour, row)[0] >= 1, "{key}'s slot");
    }
    assert!(
        painted_rows(&output, "COLOUR OF").is_empty(),
        "no colour section"
    );

    // A preset: the open tab and the capsule paint the theme's value.
    let sky = json!({ "name": "Scalp", "colour": "sky" });
    call(&mut app, "workspace.colour.set", sky);
    let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), egui::Modifiers::NONE);
    let sky = resolved(&ctx, WorkspaceColour::preset(2).unwrap());
    let (tab, capsule) = tab_and_capsule(&app, first);
    assert!(painted_in(&output, sky, tab)[2] >= 2, "Sky on the open tab");
    assert!(
        painted_in(&output, sky, capsule)[1] >= 1,
        "Sky on the capsule's border"
    );
    assert_eq!(
        painted_in(&output, custom, capsule),
        [0; 3],
        "the custom is gone"
    );
    let back = json!({ "name": "Scalp", "colour": "#3A7BD5" });
    call(&mut app, "workspace.colour.set", back);
    run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), egui::Modifiers::NONE);

    let scene = crate::control::scene_snapshot(&app);
    let said = |id: &str| {
        let mut controls = scene.controls.iter();
        let control = controls.find(|control| control.control_id == id);
        control.and_then(|control| control.description.clone())
    };
    let ids = [
        "toolbar.capsule.workspace",
        "toolbar.workspace_menu.current",
    ];
    for id in ids
        .into_iter()
        .chain(["toolbar.workspace_menu.workspace.Scalp"])
    {
        let said = said(id).unwrap_or_else(|| panic!("{id}"));
        assert!(said.ends_with("Custom #3A7BD5"), "{id}: {said}");
    }
    let corner = said(&quantick_control_wire::scene::tab_control_id(first));
    let corner = corner.expect("the tab's words");
    assert!(
        corner.starts_with("Workspace corner #3A7BD5; price "),
        "{corner}"
    );

    let mut registry = crate::control::standard_registry().unwrap();
    let scope = observer_scope("workspace.summary");
    let capture = registry
        .capture(&app, &observer_instance(), std::slice::from_ref(&scope))
        .unwrap()
        .into_serialized()
        .unwrap();
    let summary = &capture.scopes[&scope].value;
    let tabs = summary["tabs"].as_array().unwrap();
    let tab = tabs
        .iter()
        .find(|tab| tab["tab_id"] == json!(first.to_string()));
    assert_eq!(tab.unwrap()["workspace_colour"], wire);
    let rows = summary["workspaces"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["name"] == "Scalp" && row["colour"] == wire)
    );
}

/// The workspace button's 4 pt bar is the same at rest, under the pointer
/// and with its menu open: the hover fill never paints over it.
#[test]
fn the_capsule_keeps_its_bar_at_rest_hovered_and_open() {
    use quantick_control_wire::local_invoke::ActionOrigin;
    use serde_json::json;
    let (mut app, first, _, _layouts) = desk_of("workspace-capsule-bar", 0);
    for (id, input) in [
        ("workspace.save_as", json!({ "name": "Scalp" })),
        (
            "workspace.colour.set",
            json!({ "name": "Scalp", "colour": "#3A7BD5" }),
        ),
    ] {
        app.control_action(id, 1, ActionOrigin::Human, input)
            .unwrap();
    }
    let custom = egui::Color32::from_rgb(0x3A, 0x7B, 0xD5);
    let ctx = egui::Context::default();
    run_frame_at(&mut app, &ctx, FULL_HD);
    let button = app.chrome.capsule.name;
    let edge = egui::pos2(button.left() + 2.0, button.center().y);
    let hover = button.center();
    let none = egui::Modifiers::NONE;
    let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), none);
    assert_eq!(top_fill_at(&output, edge), Some(custom), "at rest");
    let moved = vec![egui::Event::PointerMoved(hover)];
    run_frame_sized(&mut app, &ctx, FULL_HD, moved, none);
    let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), none);
    assert_eq!(top_fill_at(&output, edge), Some(custom), "hovered");
    app.chrome.window_menu.tab_workspace.toggle_chip_menu(first);
    run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), none);
    let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), none);
    assert!(app.chrome.window_menu.tab_workspace.chip_menu_on(first));
    assert_eq!(top_fill_at(&output, edge), Some(custom), "menu open");
}

/// A click on the header swatch opens the popover over the menu, and the
/// scene lists its swatches and Custom….
#[test]
fn the_header_swatch_opens_the_popover_and_the_scene_lists_it() {
    let (mut app, ctx, _layouts) = popover_on("cell");
    let swatch = drawn_row(&mut app, &ctx, "workspace_menu.colour");
    click_sized(&mut app, &ctx, FULL_HD, swatch.center());
    let menu = &app.chrome.window_menu.tab_workspace;
    assert!(
        menu.colour.is_some() && menu.chip_menu.is_some(),
        "the menu stays"
    );
    drawn_row(&mut app, &ctx, "workspace_menu.colour.slate");
    let scene = crate::control::scene_snapshot(&app);
    for key in ["cobalt", "slate", "blossom", "custom"] {
        let id = format!("toolbar.workspace_menu.colour.{key}");
        assert!(
            scene
                .controls
                .iter()
                .any(|control| control.control_id == id),
            "{id}"
        );
    }
}

/// Swap reaches the colour handler with swap: the colour moves and the
/// toast says which workspace changed.
#[test]
fn swap_reaches_the_colour_handler_and_the_toast_names_the_holder() {
    let (mut app, ctx, _layouts) = popover_on("cell:colour:ask=violet");
    let held = app.book().colour("Scalp").unwrap();
    let swap = drawn_row(&mut app, &ctx, "workspace_menu.colour.swap");
    click_sized(&mut app, &ctx, FULL_HD, swap.center());
    let book = app.book();
    assert_eq!(book.colour("Scalp"), Some(preset(3)));
    assert_eq!(book.colour("Swing"), Some(held), "Scalp's old colour");
    let note = app.surfaces.toast.model_state.message();
    assert_eq!(note, Some(format!("Swing is now {}", held.name()).as_str()));
}

/// With enough workspaces for the filter field, a colour typed in Custom still
/// reaches its field: Enter gives it to the workspace, on disk and on the tab.
#[test]
fn a_typed_colour_is_applied_while_the_filter_stands_over_the_list() {
    use quantick_session::workspace_menu::CHIP_MENU_FILTER_FROM;
    use quantick_stores::workspaces::WorkspaceColour;
    let (mut app, first, _, layouts) = desk_of("colour-typed-by-filter", CHIP_MENU_FILTER_FROM);
    let menu = &mut app.chrome.window_menu.tab_workspace;
    assert!(menu.stage(first, "cell:colour:custom="));
    let ctx = egui::Context::default();
    drawn_row(&mut app, &ctx, "workspace_menu.filter");
    drawn_row(&mut app, &ctx, "workspace_menu.colour.hex");
    let typed = egui::Event::Text("#3A7BD5".to_owned());
    for event in [typed, key_press(egui::Key::Enter)] {
        run_frame_sized(&mut app, &ctx, FULL_HD, vec![event], egui::Modifiers::NONE);
    }
    let blue = WorkspaceColour::Custom([0x3A, 0x7B, 0xD5]);
    let (workspace, _) = app.runtime.book().tab_row(first);
    assert_eq!(app.book().colour(&workspace), Some(blue));
    let path = quantick_stores::workspaces::path_beside(layouts.as_ref());
    let (on_disk, _) = quantick_stores::workspaces::load(&path);
    assert_eq!(on_disk.colour(&workspace), Some(blue), "saved");
    let theme = quantick_appearance::ResolvedTheme::default();
    let chips = crate::app::title_bar::chips_of(market(&app), &[0], &theme);
    assert_eq!(chips[0].look, Some(WorkspaceLook::of(blue, &theme)));
}

/// The popover call reaches the window's own menu: it opens the menu and its
/// popover on the active tab, and Custom fills its field in the window's theme.
#[test]
fn the_popover_call_opens_the_window_s_menu_and_reads_its_theme() {
    use quantick_control_wire::local_invoke::ActionOrigin;
    use serde_json::json;
    let (mut app, _ctx, _layouts) = popover_on("cell");
    app.chrome.window_menu.tab_workspace = Default::default();
    let mut call = |input: serde_json::Value| {
        app.control_action("workspace.colour.popover", 1, ActionOrigin::Human, input)
            .unwrap_or_else(|error| panic!("{error:?}"))
    };
    let open = call(json!({ "act": "open" }));
    assert_eq!(
        (open["open"].clone(), open["face"].clone()),
        (json!(true), json!("grid"))
    );
    let custom = call(json!({ "act": "custom" }));
    let dark = app.runtime.theme().dark;
    let scalp = app.book().colour("Scalp").unwrap();
    let rgb = quantick_stores::workspaces::hex(scalp.rgb(dark));
    assert_eq!(custom["hex"], json!(rgb));
    let menu = &app.chrome.window_menu.tab_workspace;
    assert!(menu.colour.as_ref().is_some_and(|popover| popover.custom));
}

/// The switch prompt's Esc only cancels the switch, as the close prompt's
/// does: the chart under it keeps its selected drawing.
#[test]
fn the_switch_prompt_s_esc_leaves_the_chart_s_selection_alone() {
    use quantick_session::workspace_menu::WorkspaceCommand;
    let (mut app, _, _, _layouts) = scratch_desk("workspace-switch-esc");
    let tab = app.runtime.tabs.active_id();
    let drawings = &mut app.active_tab_mut().flow_pane.drawings;
    drawings.place(
        drawing_tool("horizontal-line"),
        ChartPoint::at_time(1.0, 100.0, None),
    );
    drawings.select(Some(0));
    edit_split(&mut app, tab, 0.33);
    let row = app.runtime.book().tab_row(tab);
    let set = WorkspaceCommand::Set("Default".to_owned());
    app.workspace_calls().owners().workspace_row(set);
    assert!(app.chrome.window_menu.tab_workspace.asking());
    let ctx = egui::Context::default();
    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Escape)]);
    assert!(
        !app.chrome.window_menu.tab_workspace.asking(),
        "Esc cancelled"
    );
    assert_eq!(app.runtime.book().tab_row(tab), row, "the tab stays");
    let selected = app.active_tab().flow_pane.drawings.selected();
    assert_eq!(selected, Some(0), "the drawing stays selected");
}
