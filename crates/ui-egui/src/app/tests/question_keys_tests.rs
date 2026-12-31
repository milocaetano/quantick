//! No key trades while the app asks a question: each question, in each of two
//! windows, whatever has the focus. Only the kill switch still fires.
use super::script_editor_tests::{TwoWindows, ask_to_close, ask_to_switch, fired};
use super::*;
use crate::app::menu_bar::{MenuCommand, apply_menu_command_on};
use crate::app::native_windows;
use crate::panel_test_support::TestPass as _;
use quantick_control_handlers::indicator_host::ScriptEditorPort;
use quantick_session::close_queue::{CloseAnswer, CloseScope};
use quantick_session::workspace_menu::WorkspaceCommand;
use quantick_stores::script_library::ScriptEditorAction as Action;
use quantick_ui_model::{layout_dialogs, remove_chart};
use quantick_workspace::canvas::{PaneKind, PaneMenuItem};

const SOURCE: &str = "indicator(\"Line\"); plot(close[0]);";
const SHIFT: egui::Modifiers = egui::Modifiers::SHIFT;

/// Every question [`crate::widgets::ask`] paints.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Question {
    /// The app closes over unsaved script edits.
    Quit,
    /// The app closes over its other window.
    CloseAll,
    CloseTab,
    Switch,
    DeleteLayout,
    /// Of the chart in the window it is asked in.
    RemoveChart,
}
use Question::*;
const QUESTIONS: [Question; 6] = [Quit, CloseAll, CloseTab, Switch, DeleteLayout, RemoveChart];

/// Ask `question` in window `at`, and paint it there.
fn raise(two: &mut TwoWindows, question: Question, at: usize) {
    let window = two.app.runtime.tabs.windows().windows()[at].id;
    two.frame(at, vec![], None);
    native_windows::present(&mut two.app, window);
    if question == RemoveChart {
        // Only a chart its workspace was saved with asks.
        let book = two.app.runtime.workspace.files.book_mut();
        book.book_mut().set_autosave(false);
        let save = key_press_with(egui::Key::S, egui::Modifiers::CTRL);
        two.frame(at, vec![save], None);
        native_windows::present(&mut two.app, window);
    }
    let app = &mut two.app;
    let tab = app.runtime.tabs.active_id();
    match question {
        Switch => ask_to_switch(app),
        CloseTab => ask_to_close(app),
        Quit | CloseAll => {
            let source = "indicator(\"Edited\"); plot(close[0]);".to_owned();
            if question == Quit {
                app.owners().script_editor(Action::Type { source }).unwrap();
            }
            let tabs = app.runtime.tabs.iter_with_ids().map(|(id, _)| id).collect();
            let exit = WorkspaceCommand::Close(CloseScope::App, tabs);
            apply_menu_command_on(app, &two.ctx, MenuCommand::Workspace(exit));
            if question == Quit {
                // Past the question about the other window, to the script's.
                let on = WorkspaceCommand::AnswerClose(CloseAnswer::CloseWithoutSaving);
                apply_menu_command_on(app, &two.ctx, MenuCommand::Workspace(on));
            }
        }
        DeleteLayout => {
            let layout = app.runtime.workspace.files.layouts_mut().book().at(0);
            let layout = layout.expect("a layout").id;
            let ask = layout_dialogs::Intent::RequestDelete {
                layout,
                exists: true,
            };
            app.surfaces.layout_dialogs.update(ask);
        }
        RemoveChart => {
            let panes = app.active_tab().canvas.state.panes();
            let slot = panes
                .iter()
                .find(|pane| pane.1 == PaneKind::Flow)
                .unwrap()
                .0;
            let surface = &mut app.surfaces.remove_chart;
            let pick = remove_chart::Intent::Pick(slot, PaneMenuItem::Remove);
            surface.with_scoped_updates(tab, |_| {}, |_, session| session.update(pick));
        }
    }
    two.frame(at, vec![], None);
    assert!(asking(two), "{question:?} is up in window {at}");
}

fn asking(two: &mut TwoWindows) -> bool {
    let app = &mut two.app;
    let tabs: Vec<_> = app.runtime.tabs.iter_with_ids().map(|(id, _)| id).collect();
    let remove = &mut app.surfaces.remove_chart;
    tabs.into_iter()
        .any(|tab| remove.scoped(tab).0.pending().is_some())
        || app.chrome.window_menu.tab_workspace.asking()
        || app
            .surfaces
            .layout_dialogs
            .model_state
            .pending_delete()
            .is_some()
}

fn key(two: &mut TwoWindows, at: usize, event: egui::Event) {
    two.frame(at, vec![event], None);
    two.frame(at, vec![], None);
}

#[test]
fn no_key_trades_while_a_question_is_up_but_the_kill_switch() {
    let kill = SHIFT | egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    for question in QUESTIONS {
        for (asked, at) in [(0, 0), (1, 1), (0, 1), (1, 0)] {
            for focused in [None, Some(SOURCE), Some("Make a copy")] {
                let name = format!("{question:?} of window {asked}, in {at} on {focused:?}");
                let mut two = TwoWindows::new(SOURCE);
                let focus = focused.map(|text| two.control(at, text));
                raise(&mut two, question, asked);
                two.frame(at, vec![], focus);
                let before = fired(&two.app);
                for letter in ["B", "S", "R", "F", "X"] {
                    let letter = egui::Key::from_name(letter).unwrap();
                    key(&mut two, at, key_press_with(letter, SHIFT));
                    key(&mut two, at, key_release_with(letter, SHIFT));
                    assert_eq!(fired(&two.app), before, "{name}: {letter:?}");
                }
                assert!(asking(&mut two), "{name}: no order key answers");
                key(&mut two, at, key_press_with(egui::Key::K, kill));
                let after = fired(&two.app).split_off(before.len());
                assert_eq!(after, ["trade.kill.tripped "], "{name}");
            }
        }
    }
}

/// One down as the question comes, or pressed under it, stays quiet through
/// its repeats once the question is gone; a new press acts.
#[test]
fn a_key_held_through_a_question_acts_only_once_pressed_again() {
    let (buy, cancel) = ("trade.order.placed buy", "trade.order.cancelled_all ");
    for question in QUESTIONS {
        for (letter, event) in [(egui::Key::B, buy), (egui::Key::X, cancel)] {
            for (at, first) in [(0, true), (0, false), (1, true), (1, false)] {
                let name = format!("{question:?} in {at}, {letter:?} down first: {first}");
                let mut two = TwoWindows::new(SOURCE);
                // An order for the cancel to take.
                key(&mut two, at, key_press_with(egui::Key::B, SHIFT));
                key(&mut two, at, key_release_with(egui::Key::B, SHIFT));
                if first {
                    key(&mut two, at, key_press_with(letter, SHIFT));
                }
                raise(&mut two, question, at);
                let before = fired(&two.app);
                key(&mut two, at, key_press_with(letter, SHIFT));
                key(&mut two, at, key_press(egui::Key::Escape));
                assert!(!asking(&mut two), "{name}: Esc answers");
                for _ in 0..3 {
                    key(&mut two, at, key_press_with(letter, SHIFT));
                }
                assert_eq!(fired(&two.app), before, "{name}");
                key(&mut two, at, key_release_with(letter, SHIFT));
                if question == Quit {
                    // Its cancel goes back to the edits, which take the key
                    // until the chart has the keyboard again.
                    let typed = egui::Event::Text("B".into());
                    two.frame(at, vec![key_press_with(letter, SHIFT), typed], None);
                    key(&mut two, at, key_release_with(letter, SHIFT));
                    assert_eq!(fired(&two.app), before, "{name}: typed");
                    let editor = two.app.surfaces.script_editor.model_state.editor();
                    assert!(editor.text().contains('B'), "{name}: typed");
                    key(&mut two, at, key_press(egui::Key::Escape));
                }
                key(&mut two, at, key_press_with(letter, SHIFT));
                let after = fired(&two.app).split_off(before.len());
                assert_eq!(after, [event], "{name}: pressed again");
            }
        }
    }
}

/// The panel's own close question gives way to the app's, whichever came first:
/// Esc answers the app's alone, and the edits stay.
#[test]
fn the_panel_s_close_question_gives_way_to_the_app_s() {
    use quantick_ui_model::script_editor::Intent;
    let edits = "indicator(\"Kept\"); plot(close[0]);";
    for question in QUESTIONS {
        for panel_first in [true, false] {
            let name = format!("{question:?}, the panel first: {panel_first}");
            let mut two = TwoWindows::new(SOURCE);
            raise(&mut two, question, 0);
            let source = edits.to_owned();
            let typed = Action::Type { source };
            if panel_first {
                key(&mut two, 0, key_press(egui::Key::Escape));
            }
            two.app.owners().script_editor(typed).unwrap();
            _ = two.app.surfaces.script_editor.update(Intent::Close);
            two.frame(0, vec![], None);
            let panel = |two: &TwoWindows| two.app.surfaces.script_editor.model_state.asking();
            assert_eq!(panel(&two), panel_first, "{name}");
            if panel_first {
                raise(&mut two, question, 0);
                assert!(!panel(&two), "{name}");
            }
            assert!(asking(&mut two), "{name}");
            key(&mut two, 0, key_press(egui::Key::Escape));
            assert!(!asking(&mut two) && !panel(&two), "{name}");
            let editor = two.app.surfaces.script_editor.model_state.editor();
            // Asking to quit types its own edits.
            let kept = question == Quit && panel_first || editor.text() == edits;
            assert!(kept && editor.document.is_some(), "{name}");
        }
    }
}

/// The main window's market buy, which takes the focus.
fn buy_button(two: &mut TwoWindows) -> egui::Id {
    let painted = two.frame(0, vec![], None);
    let at = painted_text_center(&painted.output, "BUY 1").expect("a Buy button");
    two.ctx.viewport(|last| {
        let widgets = last.prev_pass.widgets.layers().flat_map(|(_, all)| all);
        let under = widgets.filter(|w| w.sense.is_focusable() && w.rect.contains(at));
        under.last().expect("it takes the focus").id
    })
}

/// Enter and Space press the button that has the focus: not a Buy behind a
/// question.
#[test]
fn no_key_presses_a_buy_button_behind_a_question() {
    for question in [None].into_iter().chain(QUESTIONS.map(Some)) {
        for press in [egui::Key::Enter, egui::Key::Space] {
            let mut two = TwoWindows::new(SOURCE);
            let buy = buy_button(&mut two);
            if let Some(question) = question {
                raise(&mut two, question, 0);
            }
            two.frame(0, vec![], Some(buy));
            let before = fired(&two.app).len();
            key(&mut two, 0, key_press(press));
            let bought = fired(&two.app).len() > before;
            assert_eq!(bought, question.is_none(), "{question:?}, {press:?}");
            if asking(&mut two) {
                key(&mut two, 0, key_press(egui::Key::Tab));
                let focus = two.ctx.memory(|memory| memory.focused());
                assert_eq!(focus, Some(buy), "{question:?}: Tab stays in it");
            }
        }
    }
}

/// Nor do the repeats of the Enter that answered it, down before it or not.
#[test]
fn an_enter_held_past_its_answer_presses_nothing_until_pressed_again() {
    for (question, down_first) in [
        (DeleteLayout, false),
        (DeleteLayout, true),
        (RemoveChart, false),
        (RemoveChart, true),
    ] {
        let mut two = TwoWindows::new(SOURCE);
        let buy = buy_button(&mut two);
        let enter = || key_press(egui::Key::Enter);
        if down_first {
            key(&mut two, 0, enter());
        }
        raise(&mut two, question, 0);
        two.frame(0, vec![], Some(buy));
        let before = fired(&two.app).len();
        key(&mut two, 0, enter());
        assert!(!asking(&mut two), "{question:?}: Enter answers");
        two.frame(0, vec![], Some(buy));
        let bought = |two: &TwoWindows| fired(&two.app).len() - before;
        for _ in 0..3 {
            two.frame(0, vec![enter()], None);
        }
        assert_eq!(bought(&two), 0, "{question:?}: its repeats");
        let up = key_release_with(egui::Key::Enter, egui::Modifiers::NONE);
        key(&mut two, 0, up);
        key(&mut two, 0, enter());
        assert_eq!(bought(&two), 1, "{question:?}: pressed again");
    }
}

/// Moving the focus between windows never makes a held key new. A window that
/// loses it hears a release of each key still down, as Windows sends them.
#[test]
fn a_key_held_through_a_question_stays_quiet_as_the_focus_moves() {
    use crate::app::menu_bar::order_keys::OrderKeys;
    for (held_key, modifiers) in [
        (egui::Key::Enter, egui::Modifiers::NONE),
        (egui::Key::Space, egui::Modifiers::NONE),
        (egui::Key::B, SHIFT),
        (egui::Key::X, SHIFT),
    ] {
        let mut two = TwoWindows::new(SOURCE);
        let buy = buy_button(&mut two);
        two.ctx
            .with_plugin(|keys: &mut OrderKeys| keys.held = |_| true);
        let press = || key_press_with(held_key, modifiers);
        let release = || key_release_with(held_key, modifiers);
        raise(&mut two, DeleteLayout, 0);
        two.frame(0, vec![press()], None);
        two.frame(0, vec![key_press(egui::Key::Escape)], None);
        assert!(!asking(&mut two));
        let before = fired(&two.app);
        let focused = (held_key != egui::Key::B && held_key != egui::Key::X).then_some(buy);
        for (from, to) in [(0, 1), (1, 0), (0, 1), (1, 0)] {
            let lost = vec![release(), egui::Event::WindowFocused(false)];
            two.frame(from, lost, None);
            two.frame(to, vec![egui::Event::WindowFocused(true)], None);
            for _ in 0..3 {
                let focus = focused.filter(|_| to == 0);
                two.frame(to, vec![press()], focus);
            }
            assert_eq!(fired(&two.app), before, "{held_key:?} carried to {to}");
        }
        two.ctx
            .with_plugin(|keys: &mut OrderKeys| keys.held = |_| false);
        two.frame(0, vec![release()], focused);
        key(&mut two, 0, press());
        let after = fired(&two.app).len() - before.len();
        assert_eq!(after, 1, "{held_key:?} pressed again");
    }
}

/// Shift and a click rest an order on a chart; not while the other window asks.
#[test]
fn a_held_key_and_a_click_rest_no_order_while_the_other_window_asks() {
    for (question, rested) in [(None, 1), (Some(RemoveChart), 0)] {
        let mut two = TwoWindows::new(SOURCE);
        let window = two.app.runtime.tabs.windows().windows()[0].id;
        native_windows::present(&mut two.app, window);
        super::paper_trading_tests::print(&mut two.app, &mut 1_000_000, "100");
        two.frame(0, vec![], None);
        if let Some(question) = question {
            raise(&mut two, question, 1);
        }
        // The save's bare S armed a mark.
        two.app.surfaces.toolrail.arm(Tool::Pointer);
        two.frame(0, vec![], None);
        native_windows::present(&mut two.app, window);
        let chart = two.app.active_tab().flow_pane.frame.chart_rect;
        let at = chart.expect("laid out").egui().center() + egui::vec2(0.0, 40.0);
        for pressed in [true, false] {
            two.frame(0, held(SHIFT, press_at(at, pressed)), None);
        }
        two.frame(0, vec![], None);
        native_windows::present(&mut two.app, window);
        let orders = two.app.active_tab().paper.working_orders().len();
        assert_eq!(orders, rested, "{question:?}");
    }
}

/// A chart in a window of its own reads its Shift behind the question too.
#[test]
fn a_chart_in_its_own_window_hears_no_modifier_under_a_question() {
    use crate::floating_panes::os_window;
    use quantick_workspace::canvas::{CanvasRect, SeenWindow};
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        assert!(viewport.builder.title.as_deref() == Some("kill switch on - Quantick"));
        let mut input = egui::RawInput {
            viewport_id: viewport.ids.this,
            events: held(SHIFT, vec![]),
            ..Default::default()
        };
        input.viewports.entry(viewport.ids.this).or_default();
        ctx.test_pass(input, |ctx| ctx.root_ui(|ui| (viewport.viewport_ui_cb)(ui)));
    });
    for asking in [false, true] {
        let mut heard = None;
        _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
            crate::question_keys::hold(ctx, asking);
            let rect = CanvasRect::new(0.0, 0.0, 400.0, 300.0);
            let mut at = (rect, SeenWindow::new(rect));
            os_window(ctx, (1, 1), (rect, &mut at), Some("kill switch on"), |ui| {
                heard = Some(ui.input(|input| input.modifiers.shift));
            });
        });
        assert_eq!(heard, Some(!asking), "asking: {asking}");
    }
}
