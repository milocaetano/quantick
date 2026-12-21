use super::*;
use quantick_control_wire::orderflow_settings::open_by_hand;

#[test]
fn both_shortcuts_go_home_and_a_preset_does_not() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    press(&mut app, &ctx, egui::Key::Num1, egui::Modifiers::CTRL);
    assert!(on_home(&app), "Ctrl+1");
    app.chrome.title_bar.surface.show_market();
    press(&mut app, &ctx, egui::Key::H, CTRL_SHIFT);
    assert!(on_home(&app), "Ctrl+Shift+H");
    app.chrome.title_bar.surface.show_market();

    let before = app.active_tab().canvas.layout;
    let second = preset_layout(1);
    assert_ne!(before, second);
    press(&mut app, &ctx, egui::Key::Num2, egui::Modifiers::CTRL);
    assert_eq!(
        app.active_tab().canvas.layout,
        before,
        "Ctrl+2 left the presets"
    );
    assert!(!on_home(&app));
    press(&mut app, &ctx, egui::Key::Num2, CTRL_SHIFT);
    frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().canvas.layout,
        second,
        "Ctrl+Shift+2 is the preset"
    );
    assert!(!on_home(&app));

    let first = preset_layout(0);
    press(&mut app, &ctx, egui::Key::Num1, CTRL_SHIFT);
    frame(&mut app, &ctx);
    assert_eq!(
        app.active_tab().canvas.layout,
        first,
        "Ctrl+Shift+1 is the first preset"
    );
    assert!(!on_home(&app), "Ctrl+Shift+1 does not also fire Ctrl+1");
}

#[test]
fn close_commands_close_nothing_on_home_and_ctrl_tab_returns_to_the_same_market() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let active = app.runtime.tabs.active_id();
    let at = home_rect(&app).center();
    click_sized(&mut app, &ctx, WINDOW, at);
    assert!(on_home(&app));

    press(&mut app, &ctx, egui::Key::W, egui::Modifiers::CTRL);
    assert_eq!(app.runtime.tabs.len(), 2, "Ctrl+W closes nothing on Home");
    assert!(on_home(&app));

    press(&mut app, &ctx, egui::Key::Tab, egui::Modifiers::CTRL);
    assert!(!on_home(&app));
    assert_eq!(
        app.runtime.tabs.active_id(),
        active,
        "Ctrl+Tab lands where it left"
    );
    press(&mut app, &ctx, egui::Key::Num1, egui::Modifiers::CTRL);
    press(&mut app, &ctx, egui::Key::Tab, CTRL_SHIFT);
    assert!(!on_home(&app));
    assert_eq!(app.runtime.tabs.active_id(), active);
}

#[test]
fn the_home_tab_has_no_close_target_and_a_click_inside_it_only_shows_home() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let home = home_rect(&app);
    assert!(
        home.right() <= chip_rect(&app, 0).left(),
        "Home is first and overlaps no market"
    );
    for x in [home.left() + 2.0, home.center().x, home.right() - 2.0] {
        click_sized(&mut app, &ctx, WINDOW, egui::pos2(x, home.center().y));
        assert!(on_home(&app));
        assert_eq!(app.runtime.tabs.len(), 2);
        app.chrome.title_bar.surface.show_market();
    }
}

/// Each key press carries its own modifiers; the frame's may have moved on by
/// the time it is read.
#[test]
fn the_number_shortcut_reads_the_press_not_the_frame() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    let keys = |app: &mut QuantickApp, pressed, held| {
        let event = key_press_with(egui::Key::Num1, pressed);
        run_frame_sized(app, &ctx, WINDOW, vec![event], held);
        frame(app, &ctx);
    };

    // Shift already released as the frame reads it: still a preset.
    keys(&mut app, CTRL_SHIFT, egui::Modifiers::CTRL);
    assert!(!on_home(&app), "Ctrl+Shift+1 is never Home");

    // Shift went down after the press, in the same frame.
    keys(&mut app, egui::Modifiers::CTRL, CTRL_SHIFT);
    assert!(on_home(&app), "Ctrl+1 is not refused for a later Shift");
    app.chrome.title_bar.surface.show_market();

    keys(&mut app, egui::Modifiers::CTRL, egui::Modifiers::CTRL);
    assert!(on_home(&app));
    app.chrome.title_bar.surface.show_market();

    let alt_gr = egui::Modifiers::CTRL.plus(egui::Modifiers::ALT);
    keys(&mut app, alt_gr, egui::Modifiers::CTRL);
    assert!(!on_home(&app), "Ctrl+Alt+1 is AltGr typing");
}

/// egui's `wants_keyboard_input` is true for any focus, so this needs a focused
/// widget that takes no text.
#[test]
fn a_focused_button_blocks_closing_a_tab_but_not_going_home() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let focus = || {
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("a focused button")));
    };

    focus();
    press(&mut app, &ctx, egui::Key::W, egui::Modifiers::CTRL);
    assert_eq!(app.runtime.tabs.len(), 2, "the Ctrl+W gate still holds");

    focus();
    press(&mut app, &ctx, egui::Key::Num1, egui::Modifiers::CTRL);
    assert!(on_home(&app), "Ctrl+1");
    app.chrome.title_bar.surface.show_market();

    focus();
    press(&mut app, &ctx, egui::Key::H, CTRL_SHIFT);
    assert!(on_home(&app), "Ctrl+Shift+H");

    focus();
    press(&mut app, &ctx, egui::Key::Tab, egui::Modifiers::CTRL);
    assert!(!on_home(&app), "and the way back is not trapped either");
}

#[test]
fn a_text_field_keeps_both_home_shortcuts() {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx);
    app.surfaces
        .market_palette
        .update(quantick_ui_model::market_palette::Intent::Open {
            query: String::new(),
            switching: None,
        });
    frame(&mut app, &ctx);
    frame(&mut app, &ctx);
    assert!(ctx.memory(|memory| memory.focused().is_some()), "the field");

    press(&mut app, &ctx, egui::Key::Num1, egui::Modifiers::CTRL);
    assert!(!on_home(&app), "Ctrl+1 while typing");
    press(&mut app, &ctx, egui::Key::H, CTRL_SHIFT);
    assert!(!on_home(&app), "Ctrl+Shift+H while typing");
}

/// Closing a replay ends a session the trader cannot see from Home, exactly as
/// Close Tab would, so the menu entry stands down the same way.
#[test]
fn close_replay_is_refused_while_home_hides_the_chart() {
    use crate::app::menu_bar::MenuCommand;
    use quantick_session::window_act::WindowAct;
    assert!(MenuCommand::window(WindowAct::CloseReplay).needs_chart());
}

#[test]
fn the_menu_seam_refuses_chart_commands_on_home_and_keeps_the_rest() {
    use super::super::menu_bar::{MenuCommand, apply_menu_command_on};
    use quantick_session::window_act::WindowAct;
    use quantick_stores::ui_state::PanelSection;
    use quantick_ui_model::command::UiCommand;
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    let _second = two_tabs(&mut app, &ctx);
    let preset = &crate::canvas_layout::LAYOUT_PRESETS[2];
    let layout = app.active_tab().canvas.layout;
    let legend = app.active_tab().focused_pane().legend_collapsed;
    let context = app.active_tab().canvas.folds().0;
    assert_ne!(layout, preset_layout(2));

    show_home(app.as_window()).unwrap();
    apply_menu_command_on(
        &mut app,
        &ctx,
        MenuCommand::Invoke(quantick_control_wire::workspace::apply_preset(preset.id)),
    );
    apply_menu_command_on(&mut app, &ctx, MenuCommand::window(WindowAct::ToggleLegend));
    apply_menu_command_on(
        &mut app,
        &ctx,
        MenuCommand::window(WindowAct::ToggleContextCharts),
    );
    let buy = quantick_session::paper::TradeCommand::Market {
        side: quantick_engine::Side::Buy,
    };
    apply_menu_command_on(&mut app, &ctx, MenuCommand::Ui(UiCommand::Trade(buy)));
    let tab = app.runtime.tabs.active_id();
    apply_menu_command_on(
        &mut app,
        &ctx,
        MenuCommand::Invoke(open_by_hand(tab, PanelSection::L2)),
    );
    frame(&mut app, &ctx);
    assert!(on_home(&app));
    assert_eq!(app.runtime.tabs.len(), 2);
    let tab = app.active_tab();
    assert_eq!(tab.canvas.layout, layout);
    assert_eq!(tab.focused_pane().legend_collapsed, legend);
    assert_eq!(tab.canvas.folds().0, context);
    assert!(tab.paper.is_flat());
    assert!(!tab.tape().settings_panel.is_open(), "as Ctrl+Shift+O");

    // What is not the chart's still works, and the window stays on Home.
    let dock = app.surfaces.dock.visible();
    apply_menu_command_on(&mut app, &ctx, MenuCommand::window(WindowAct::ToggleDock));
    assert_ne!(app.surfaces.dock.visible(), dock, "window commands");
    apply_menu_command_on(
        &mut app,
        &ctx,
        MenuCommand::window(WindowAct::Open("replay_browser")),
    );
    assert!(on_home(&app));
    app.apply_tab_action(TabAction::Activate(0));
    assert!(!on_home(&app), "tab commands");

    // The same commands do act on a market.
    apply_menu_command_on(
        &mut app,
        &ctx,
        MenuCommand::Invoke(quantick_control_wire::workspace::apply_preset(preset.id)),
    );
    assert_eq!(app.active_tab().canvas.layout, preset_layout(2));
}
