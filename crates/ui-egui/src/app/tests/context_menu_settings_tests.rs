//! The chart menu's settings doors: right under "chart layers", the footprint's
//! window, and on the flow pane the gear's panel opened on its L2 or bubbles
//! section, by a real click on the drawn menu.
use crate::panel_test_support::TestPass as _;

use super::*;
use crate::panel_test_support::ShowInRoot as _;
use quantick_stores::candle_settings::ChartSettingsTab;
use quantick_stores::ui_state::PanelSection;

const SCREEN: egui::Rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 700.0));

fn menu_frame(app: &mut QuantickApp, ctx: &egui::Context, events: Vec<egui::Event>) {
    with_flow_pane(app, |pane, chrome| {
        let _ = ctx.test_pass(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .show_in_root(ctx, |ui| pane.draw_layer_menu(ui, chrome));
            },
        );
    });
}

fn offered(app: &QuantickApp) -> Vec<&'static str> {
    let menu = &app.active_tab().flow_pane.context_menu;
    menu.menu_rects.iter().map(|(label, _)| *label).collect()
}

/// Draw the menu, click `label` in it, and let the window drain the asks.
fn click(app: &mut QuantickApp, menu: &egui::Context, label: &str) {
    menu_frame(app, menu, Vec::new());
    let pos = app
        .active_tab()
        .flow_pane
        .context_menu
        .menu_rects
        .iter()
        .find(|(entry, _)| *entry == label)
        .unwrap_or_else(|| panic!("{label} is offered"))
        .1
        .egui()
        .center();
    menu_frame(
        app,
        menu,
        vec![
            egui::Event::PointerMoved(pos),
            pointer_button(pos, true),
            pointer_button(pos, false),
        ],
    );
    let calls = crate::app::canvas_wiring::settle_pane_asks(app);
    quantick_shell_runtime::hand_calls::run_all(app.as_window(), calls);
}

#[test]
fn the_flow_menu_groups_its_settings_doors() {
    let menu = egui::Context::default();
    let (mut app, _events, _commands, _book) = test_app();
    menu_frame(&mut app, &menu, Vec::new());
    let labels = offered(&app);
    let at = labels
        .iter()
        .position(|label| *label == "configure footprint")
        .expect("the footprint door is in the main menu");
    assert_eq!(
        labels[at..at + 3],
        ["configure footprint", "configure L2", "configure bubbles"],
        "the three settings doors sit together"
    );
}

#[test]
fn the_l2_and_bubbles_entries_open_the_gears_panel_on_their_section() {
    let menu = egui::Context::default();
    for (label, section) in [
        ("configure L2", PanelSection::L2),
        ("configure bubbles", PanelSection::Bubbles),
    ] {
        let (mut app, _events, _commands, _book) = test_app();
        assert!(!app.active_tab().tape().settings_panel.is_open());
        click(&mut app, &menu, label);
        let symbol = app.active_tab().core.symbol.clone();
        let mut folds = quantick_stores::ui_state::AssetFolds::default();
        let panel = &mut app.active_tab_mut().tape_mut().settings_panel;
        assert!(panel.is_open(), "{label} opens the panel");
        assert_eq!(
            panel.take_request(&symbol, &mut folds),
            Some(section),
            "{label} lands on its own section"
        );
    }
}

#[test]
fn the_footprint_entry_opens_the_footprint_window() {
    let menu = egui::Context::default();
    let (mut app, _events, _commands, _book) = test_app();
    click(&mut app, &menu, "configure footprint");
    assert!(
        app.surfaces
            .chart_settings
            .model_state
            .is_open_on(ChartSettingsTab::Footprint)
    );
}

/// A secondary click at `at`, a frame for the press and one for the release.
fn right_click(h: &mut AppHarness, at: egui::Pos2) {
    let secondary = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let down = vec![egui::Event::PointerMoved(at), secondary(true)];
    step_with(h, [down, vec![secondary(false)], vec![]]);
}

const DOOR: &str = "configure footprint\u{2026}";

/// A context chart's menu offers its footprint door and no flow doors, and
/// the window it opens edits that chart: the menu's chart takes focus.
#[test]
fn a_context_charts_footprint_door_edits_that_chart() {
    let (mut h, _commands) = split_harness(40);
    let side = PaneSide::Time(0);
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    h.step();
    let target = pane_point(h.state(), side);
    right_click(&mut h, target);
    let texts = painted_text(h.output());
    assert!(
        !texts.iter().any(|text| text == "configure L2\u{2026}"),
        "the gear's panel belongs to the flow pane: {texts:?}"
    );
    let door = painted_text_center(h.output(), DOOR)
        .unwrap_or_else(|| panic!("the footprint door is in the main menu: {texts:?}"));
    click_at(&mut h, door);
    h.step();
    let settings = &h.state().surfaces.chart_settings.model_state;
    assert!(settings.is_open_on(ChartSettingsTab::Footprint));
    assert_eq!(
        h.state().active_tab().focused_side(),
        side,
        "the footprint window edits the chart whose menu asked"
    );
}

/// Wiring for [`quantick_ui_model::menu_close`]: a second right-click on the
/// chart keeps its context menu open and moves it to the new point.
#[test]
fn a_second_right_click_moves_the_context_menu() {
    let (mut h, _commands) = split_harness(40);
    let chart = h.state().active_tab().flow_pane.frame.chart_area;
    let chart = chart.expect("the flow pane laid out").egui();
    right_click(&mut h, chart.min + egui::vec2(200.0, 160.0));
    let first = painted_text_center(h.output(), DOOR).expect("the first right-click opens it");
    // Up and left of the first, clear of the menu that opened down from it.
    right_click(&mut h, chart.min + egui::vec2(40.0, 40.0));
    let second = painted_text_center(h.output(), DOOR).expect("the second keeps it open");
    assert!(
        second.distance(first - egui::vec2(160.0, 120.0)) < 1.0,
        "it moved with the pointer: {first:?} -> {second:?}"
    );
}
