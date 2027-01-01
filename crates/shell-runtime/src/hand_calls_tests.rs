use super::*;
use quantick_control_handlers::notify::Attention;
use quantick_control_wire::notify::AgentPopup;

/// Refuses its second call.
#[derive(Default)]
struct Window {
    ran: usize,
    toasts: Vec<String>,
}
impl Hand for Window {
    fn invoke(&mut self, _: Invoke) -> HandResult {
        self.ran += 1;
        if self.ran == 2 {
            return Err(ControlError::invalid_request("refused"));
        }
        Ok(serde_json::Value::Null)
    }
}
impl Attention for &mut Window {
    fn show_popup(&mut self, _: AgentPopup) {}
    fn show_toast(&mut self, message: String) {
        self.toasts.push(message);
    }
    fn sound_alert(&mut self) -> Option<String> {
        None
    }
}
impl Lend<Notify> for Window {
    fn lend(&mut self) -> Box<dyn Attention + '_> {
        Box::new(self)
    }
}

#[test]
fn a_refusal_ends_the_run_and_is_toasted() {
    let mut window = Window::default();
    let call = || quantick_control_wire::alerts::open();
    run_until_refused(&mut window, [call(), call(), call()]);
    assert_eq!(window.ran, 2);
    assert_eq!(window.toasts, ["refused"]);
}

/// The save an exit owes goes back to it with its outcome, and so does one
/// something else made first, which leaves no call. A row that owes none asks
/// nothing more.
#[test]
fn an_exit_hears_how_the_save_it_owed_went() {
    use std::cell::RefCell;
    let call = quantick_control_wire::alerts::open;
    for (owed, refusal) in [
        (None, None),
        (Some(0), None),
        (Some(1), None),
        (Some(2), Some("refused")),
    ] {
        let (mut window, rows) = (Window::default(), RefCell::new(Vec::new()));
        workspace_row(&mut window, WorkspaceCommand::BeginNew, |_, row| {
            let first = rows.borrow().is_empty();
            rows.borrow_mut().push(row);
            let owed = owed.filter(|_| first)?;
            Some((0..owed).map(|_| call()).collect())
        });
        let mut expected = vec![WorkspaceCommand::BeginNew];
        if owed.is_some() {
            let refusal = refusal.map(str::to_owned);
            expected.push(WorkspaceCommand::ScriptSaved(refusal));
        }
        assert_eq!(rows.into_inner(), expected);
        assert_eq!(window.toasts, Vec::from_iter(refusal));
    }
}

#[test]
fn a_refused_canvas_act_is_toasted_and_the_acts_after_it_still_run() {
    use quantick_control_handlers::canvas::by_hand;
    use quantick_workspace::canvas::CanvasCommand::Restore;
    let mut window = Window::default();
    run_all(&mut window, [0, 1, 2].map(|slot| by_hand(Restore { slot })));
    assert_eq!(window.ran, 3);
    assert_eq!(window.toasts, ["refused"]);
}

#[test]
fn a_refused_settings_call_is_toasted_and_only_the_themes_words_come_back() {
    use quantick_control_handlers::{appearance, desk::row_by_hand};
    use quantick_control_wire::settings_sections::{SettingSwitch, SettingsAct};
    let theme = appearance::by_hand(quantick_stores::appearance::Builtin::Light);
    for (call, answered) in [
        (
            row_by_hand(SettingsAct::Switch(SettingSwitch::PerfReadings, true)),
            None,
        ),
        (theme, Some("refused".to_owned())),
    ] {
        let mut window = Window::default();
        assert_eq!(settings_call(&mut window, call.clone()), None, "it ran");
        assert!(window.toasts.is_empty());
        assert_eq!(settings_call(&mut window, call), answered);
        assert_eq!(window.toasts, ["refused"]);
    }
}

/// The mark, the rail's magnet and a pane's close button.
#[test]
fn an_act_that_never_told_the_trader_of_a_refusal_stays_silent() {
    let mut window = Window::default();
    for act in [
        |window: &mut Window| take_mark(window, None),
        |window: &mut Window| flip_rail_magnet(window, true),
        |window: &mut Window| close_widget(window, "tape"),
    ] {
        // The second is the one it refuses.
        window.ran = 1;
        act(&mut window);
        assert_eq!(window.ran, 2);
    }
    assert!(window.toasts.is_empty());
}
