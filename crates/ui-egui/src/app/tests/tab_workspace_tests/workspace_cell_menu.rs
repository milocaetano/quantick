use super::*;

/// The chip names the market the status bar names, and no workspace or mark:
/// the capsule's name and mark are the book's row, with autosave off and an
/// edit held. That autosave on never marks is `quantick_workspace`'s
/// `autosave_writes_an_edit_through_after_a_quiet_second_and_never_marks`.
#[test]
fn chip_and_snapshot_read_one_state() {
    let (mut app, first, second, _layouts) = scratch_desk("workspace-one-state");
    app.book_mut().set_autosave(false);
    edit_split(&mut app, first, 0.31);
    let theme = quantick_appearance::ResolvedTheme::default();
    let labels: Vec<String> = crate::app::title_bar::chips_of(market(&app), &[0, 1], &theme)
        .iter()
        .map(|chip| chip.label.to_owned())
        .collect();
    for (index, tab) in [first, second].into_iter().enumerate() {
        app.runtime.tabs.select(index);
        let status = app.status_model();
        let (symbol, venue) = quantick_workspace::arrangement::strip::chip_parts(&labels[index]);
        assert_eq!(
            (symbol, venue),
            (status.symbol.as_str(), status.venue.as_str())
        );
        let capsule = crate::app::chrome::capsule::snapshot(&app, &egui::Context::default());
        let (name, unsaved, _) = capsule.marks();
        assert_eq!((name.to_owned(), unsaved), app.runtime.book().tab_row(tab));
    }
    assert!(app.runtime.book().tab_row(first).1 && !app.runtime.book().tab_row(second).1);
}

/// Wiring: the window's `⋮` rows reach the journal, a menu switch leaving the
/// row the control call leaves. That a menu delete does too, payload for
/// payload, is `quantick_control_handlers`'s
/// `a_menu_set_and_delete_journal_the_rows_the_calls_do`.
#[test]
fn a_menu_switch_journals_what_the_control_call_does() {
    use quantick_control_wire::local_invoke::ActionOrigin;
    use quantick_session::workspace_menu::WorkspaceCommand;
    use serde_json::json;
    let (mut app, _, _, _layouts) = scratch_desk("workspace-menu-journal");
    let tab = app.runtime.tabs.active_id();
    let call = |app: &mut QuantickApp, id: &str, input: serde_json::Value| {
        app.control_action(id, 1, ActionOrigin::Human, input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"));
    };
    let menu = |app: &mut QuantickApp, command| {
        _ = commands(app.as_window()).send(UiCommand::Workspace(command))
    };

    call(&mut app, "workspace.save_as", json!({ "name": "Scalp" }));
    call(&mut app, "tab.workspace.set", json!({ "name": "Default" }));
    call(&mut app, "tab.workspace.set", json!({ "name": "Scalp" }));
    menu(&mut app, WorkspaceCommand::Set("Default".to_owned()));
    let rows = workspace_journal(&app);
    assert_eq!(rows.len(), 3, "one row per switch: {rows:?}");
    assert_eq!(rows[2], rows[0], "the menu's switch is the call's");
    assert_eq!(rows[0].1["tab_id"], json!(tab.to_string()));
    assert_eq!(app.runtime.book().tab_row(tab).0, "Default");
}

/// A torn-off window's cell opens the menu on its own tab, the main window's
/// tab never sees it, and a row chosen there changes only that tab.
#[test]
fn the_cell_menu_in_a_torn_off_window_acts_on_that_windows_tab() {
    use quantick_session::workspace_menu::WorkspaceCommand;
    use quantick_workspace::arrangement::{TabId, windows::TransferTarget};
    let (mut app, first, second, _layouts) = scratch_desk("workspace-cell-window");
    let first_before = app.runtime.book().tab_row(first);
    let tabs = &mut app.runtime.tabs;
    let child = tabs
        .transfer_tab(TabId(second), TransferTarget::NewWindow, 0)
        .unwrap()
        .destination;
    tabs.focus_window(child).unwrap();
    tabs.present_window(child).unwrap();
    assert_eq!(app.runtime.tabs.active_id(), second);
    let cell = egui::Rect::from_min_size(egui::pos2(10.0, 700.0), egui::vec2(90.0, 20.0));
    let ctx = egui::Context::default();
    let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
        crate::app::menu_bar::workspace_cell(&mut app, ctx, Some(cell), true);
    });
    let menu = &app.chrome.window_menu.tab_workspace;
    assert!(menu.chip_menu_on(second));
    assert!(!menu.chip_menu_on(first), "the main window's tab");

    let menu = |app: &mut QuantickApp, command| {
        _ = commands(app.as_window()).send(UiCommand::Workspace(command))
    };
    menu(&mut app, WorkspaceCommand::BeginNew);
    let dialog = app.chrome.window_menu.tab_workspace.dialog.as_mut();
    dialog.expect("the name comes first").name = "Blank".to_owned();
    menu(&mut app, WorkspaceCommand::SubmitDialog);
    let book = app.runtime.book();
    assert_eq!(book.tab_row(second), ("Blank".to_owned(), false));
    assert_eq!(book.tab_row(first), first_before);
}

/// Opening the menu again and again leaves egui no area state per opening.
#[test]
fn reopening_the_cell_menu_keeps_one_area_state_per_tab() {
    let (mut app, _, _, _layouts) = desk_of("workspace-menu-reopen", 0);
    let ctx = egui::Context::default();
    let cycle = |app: &mut QuantickApp, count: usize| {
        for _ in 0..count {
            open_cell_menu(app, &ctx);
            app.chrome.window_menu.tab_workspace.close_chip_menu();
            run_frame_at(app, &ctx, FULL_HD);
        }
    };
    cycle(&mut app, 2);
    let settled = stored_areas(&ctx);
    cycle(&mut app, 30);
    assert_eq!(stored_areas(&ctx), settled, "30 more openings");
}

/// Designer B at the trader's nine workspaces, in Dark and in Light: 320
/// wide, no taller than the model, 4 below the capsule's name with its right
/// edge on the name's, every row in view.
#[test]
fn the_cell_menu_is_designer_b_s_size_in_dark_and_light() {
    use quantick_session::workspace_menu::{CHIP_MENU_DROP_PT, CHIP_MENU_WIDTH_PT};
    for theme in [
        quantick_appearance::Builtin::Dark,
        quantick_appearance::Builtin::Light,
    ] {
        let (mut app, first, _, _layouts) = scratch_desk("workspace-menu-b-size");
        app.runtime.appearance.apply_builtin(theme, false).unwrap();
        app.runtime.tabs.select(0);
        fill_book(&mut app, first, 9);
        let ctx = egui::Context::default();
        let shown = open_cell_menu(&mut app, &ctx);
        let (menu, name) = (shown.menu, shown.name);
        eprintln!("{theme:?}, 9 workspaces: {menu:?} under {name:?}");
        assert!(
            (menu.width() - CHIP_MENU_WIDTH_PT).abs() < 0.5,
            "{theme:?}: {} wide",
            menu.width()
        );
        let most = model_height(&shown, 9);
        assert_eq!(most, 482.0);
        assert!(
            (menu.height() - most).abs() < 0.5,
            "{theme:?}: {} tall, the model says {most}",
            menu.height()
        );
        assert_eq!(menu.min, menu.min.round(), "{theme:?}: on whole pixels");
        assert!((menu.right() - name.right()).abs() < 1.0, "{theme:?}");
        assert!((menu.top() - name.bottom() - CHIP_MENU_DROP_PT).abs() < 1.0);
        assert_eq!(shown.listed().len(), 9, "{theme:?}: every row in view");
    }
}

/// Thirty workspaces: the list scrolls under a fixed header and footer, the
/// filter stands over it and the tab's own row is in view on open. What the
/// scene says of each part is `quantick_control_handlers`'s
/// `the_scene_reads_the_header_rows_filter_and_footer`.
#[test]
fn thirty_workspaces_scroll_under_the_filter_and_over_the_footer() {
    let (mut app, first, _, _layouts) = desk_of("workspace-menu-b-scene", 30);
    let ctx = egui::Context::default();
    let shown = open_cell_menu(&mut app, &ctx);
    let (painted, most) = (shown.menu.height(), model_height(&shown, 30));
    assert_eq!(most, 523.0);
    assert!(
        (painted - most).abs() < 0.5,
        "painted {painted}, the model {most}"
    );
    let field = shown.row("workspace_menu.filter").expect("the filter");
    for row in shown.listed() {
        assert!(row.top() >= field.bottom() + 4.0, "{row:?} under {field:?}");
        assert_eq!(row.min.y, row.min.y.round(), "{row:?} on a whole pixel");
    }
    let top_row = shown.listed()[0];
    assert_eq!(
        (field.left(), field.right()),
        (top_row.left(), top_row.right()),
        "one extent"
    );
    let listed = shown.listed().len();
    assert!((9..=11).contains(&listed), "{listed} rows in view");
    let (own, _) = app.runtime.book().tab_row(first);
    let own = format!("workspace_menu.workspace.{own}");
    assert!(shown.row(&own).is_some(), "the tab's own row in view");
    let footer = shown.row("workspace_menu.new").expect("New");
    for row in shown.listed() {
        assert!(
            row.bottom() <= footer.top(),
            "{row:?} over the footer {footer:?}"
        );
    }
}

/// Every name that fits the row paints whole over its summary, at nine
/// workspaces and at thirty.
#[test]
fn names_that_fit_paint_whole_over_their_summaries() {
    for count in [9, 30] {
        let (mut app, _, second, _layouts) = scratch_desk("workspace-menu-b-names");
        fill_named(&mut app, second, count);
        app.runtime.tabs.select(0);
        let ctx = egui::Context::default();
        let shown = open_cell_menu(&mut app, &ctx);
        let output = run_frame_sized(&mut app, &ctx, FULL_HD, Vec::new(), egui::Modifiers::NONE);
        let scene = crate::control::scene_snapshot(&app);
        let rows = (scene.controls.iter()).filter(|control| {
            control
                .control_id
                .starts_with("toolbar.workspace_menu.workspace.")
        });
        let mut checked = 0;
        for row in rows {
            let painted = painted_rows(&output, &row.label);
            let whole = painted
                .iter()
                .any(|(text, cut, _)| *text == row.label && !cut);
            assert!(whole, "{count}: {} whole: {painted:?}", row.label);
            // The scene ends the summary with the colour's words, which the
            // row paints as its slot, not as text.
            let said = row.description.clone().expect("a summary");
            let summary = said
                .rsplit_once(" \u{b7} ")
                .map_or(said.as_str(), |(s, _)| s);
            let under = painted_rows(&output, summary);
            assert!(!under.is_empty(), "{count}: {summary} painted");
            checked += 1;
        }
        eprintln!("{count} workspaces: {checked} rows in {:?}", shown.menu);
        assert!(checked >= 9, "{count}: {checked} rows checked");
    }
}

/// A click on a row puts the tab on that workspace and closes the menu; a
/// click on the tab's own row only closes it.
#[test]
fn a_click_on_a_row_switches_the_tab_and_closes_the_menu() {
    let (mut app, first, _, _layouts) = desk_of("workspace-menu-b-click", 9);
    let ctx = egui::Context::default();
    let shown = open_cell_menu(&mut app, &ctx);
    let default = shown
        .row("workspace_menu.workspace.Default")
        .expect("Default");
    click_sized(&mut app, &ctx, FULL_HD, default.center());
    run_frame_at(&mut app, &ctx, FULL_HD);
    let store = app.runtime.book();
    assert_eq!(store.tab_row(first).0, "Default");
    let menu = &app.chrome.window_menu.tab_workspace;
    assert!(!menu.chip_menu_on(first), "the menu closed");
    let shown = open_cell_menu(&mut app, &ctx);
    let own = shown
        .row("workspace_menu.workspace.Default")
        .expect("its own");
    click_sized(&mut app, &ctx, FULL_HD, own.center());
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert_eq!(app.runtime.book().tab_row(first).0, "Default");
    assert!(!app.chrome.window_menu.tab_workspace.chip_menu_on(first));
}

/// The `?` menu's Workspace submenu keeps to the window with thirty
/// workspaces: twelve rows scroll, the rows after them stay in view.
#[test]
fn the_window_menu_workspace_submenu_stays_inside_the_window() {
    let (mut app, _, _, _layouts) = desk_of("workspace-submenu-bounded", 30);
    let ctx = egui::Context::default();
    let (_, submenu, output) = open_workspace_submenu(&mut app, &ctx);
    eprintln!("window submenu, 30 workspaces: {submenu:?}");
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, TEST_WINDOW);
    assert!(window.contains_rect(submenu), "{submenu:?}");
    for row in [
        "Manage workspaces\u{2026}",
        "Layouts",
        "Save as new\u{2026}",
    ] {
        let at = painted_text_center(&output, row).unwrap_or_else(|| panic!("{row}"));
        assert!(submenu.contains(at), "{row} at {at:?} out of {submenu:?}");
    }
    let listed = painted_text(&output)
        .iter()
        .filter(|text| text.starts_with("Desk "))
        .count();
    assert!(listed <= 13, "{listed} workspace rows painted");
}

/// Where the Workspace submenu meets the `?` menu, the menu is on top, as
/// it was before the rows were shared, and nine workspaces list whole.
#[test]
fn the_window_menu_covers_its_workspace_submenu_and_lists_nine_whole() {
    let (mut app, _, _, _layouts) = desk_of("workspace-submenu-order", 9);
    let ctx = egui::Context::default();
    let (menu, submenu, output) = open_workspace_submenu(&mut app, &ctx);
    let overlap = menu.intersect(submenu);
    eprintln!("menu {menu:?}, submenu {submenu:?}, overlap {overlap:?}");
    if overlap.is_positive() {
        let top = ctx.layer_id_at(overlap.center()).expect("a layer");
        let menu_layer = egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique(("window_menu_pane", 0)),
        );
        assert_eq!(top, menu_layer, "the submenu draws over the menu");
    }
    let names = app.book().list();
    for row in names {
        assert!(
            painted_text_center(&output, &row.name).is_some(),
            "{}",
            row.name
        );
    }
}

/// A tab on a workspace other than Default, landing on it the frame its menu
/// opens, keeps the menu open: by the toggle and by a click on the capsule's
/// name, on either tab of the strip.
#[test]
fn the_cell_menu_stays_open_on_a_tab_on_another_workspace() {
    for index in [0, 1] {
        let (mut app, _, _, _layouts) = desk_of("workspace-menu-b-stays", 4);
        app.runtime.tabs.select(index);
        let tab = app.runtime.tabs.active_id();
        let name = app.book().list().last().unwrap().name.clone();
        assert_ne!(name, "Default");
        set_tab_workspace(&mut app.workspace_calls().owners(), tab, &name).unwrap();
        app.chrome.window_menu.tab_workspace.toggle_chip_menu(tab);
        let ctx = egui::Context::default();
        for frame in 0..12 {
            run_frame_at(&mut app, &ctx, FULL_HD);
            let on = app.chrome.window_menu.tab_workspace.chip_menu_on(tab);
            assert!(on, "tab {index}: closed on frame {frame}");
        }
        assert_eq!(app.runtime.book().tab_row(tab).0, name);
        app.chrome.window_menu.tab_workspace.toggle_chip_menu(tab);
        run_frame_at(&mut app, &ctx, FULL_HD);
        let name = (app.chrome.toolbar_controls.iter())
            .find(|control| control.id == "toolbar.capsule.workspace")
            .expect("the capsule's name")
            .rect;
        click_sized(&mut app, &ctx, FULL_HD, name.center());
        for frame in 0..12 {
            run_frame_at(&mut app, &ctx, FULL_HD);
            let on = app.chrome.window_menu.tab_workspace.chip_menu_on(tab);
            assert!(on, "tab {index}: clicked open, closed on frame {frame}");
        }
    }
}

/// A click outside the open menu closes it and reaches nothing under it:
/// the window's top layer there is the menu's shield, and an armed drawing
/// tool draws nothing.
#[test]
fn a_click_outside_closes_the_menu_and_goes_no_further() {
    use crate::toolrail::Tool;
    let (mut app, first, _, _layouts) = desk_of("workspace-menu-b-outside", 9);
    let ctx = egui::Context::default();
    open_cell_menu(&mut app, &ctx);
    let chart = egui::pos2(400.0, 500.0);
    let top = ctx.layer_id_at(chart).expect("a layer");
    assert_eq!(top.order, egui::Order::Middle, "the shield takes the click");
    let tool = Tool::Drawing(drawing_tool("horizontal-line"));
    app.surfaces.toolrail.arm(tool);
    click_sized(&mut app, &ctx, FULL_HD, chart);
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert!(
        !app.chrome.window_menu.tab_workspace.chip_menu_on(first),
        "closed"
    );
    assert_eq!(drawings(&app), 0, "the click went no further");
}

/// Only the switch and its label toggle Autosave: a click on the row's
/// state words changes nothing and leaves the menu open.
#[test]
fn only_the_switch_toggles_autosave() {
    let (mut app, first, _, _layouts) = desk_of("workspace-menu-b-switch", 9);
    let ctx = egui::Context::default();
    let shown = open_cell_menu(&mut app, &ctx);
    let before = app.book().autosave();
    let switch = shown.row("workspace_menu.autosave").expect("the toggle");
    let words = egui::pos2(shown.menu.right() - 20.0, switch.center().y);
    assert!(
        !switch.contains(words),
        "the state words lie outside the toggle"
    );
    click_sized(&mut app, &ctx, FULL_HD, words);
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert_eq!(app.book().autosave(), before);
    assert!(
        app.chrome.window_menu.tab_workspace.chip_menu_on(first),
        "still open"
    );
    click_sized(&mut app, &ctx, FULL_HD, switch.center());
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert_eq!(app.book().autosave(), !before);
}

/// Typed into the filter and Enter in one frame: the keystroke narrows the
/// list before Enter reads it.
#[test]
fn typing_then_enter_in_one_frame_switches_to_the_match() {
    let (mut app, first, _, _layouts) = desk_of("workspace-menu-b-one-frame", 14);
    let ctx = egui::Context::default();
    open_cell_menu(&mut app, &ctx);
    let both = vec![
        egui::Event::Text("desk 05".to_owned()),
        key_press(egui::Key::Enter),
    ];
    run_frame_sized(&mut app, &ctx, FULL_HD, both, egui::Modifiers::NONE);
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert_eq!(app.runtime.book().tab_row(first).0, "Desk 05");
}
