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
    use quantick_control_wire::settings_sections::SettingsAct::RecordDeals;
    let theme = appearance::by_hand(quantick_stores::appearance::Builtin::Light);
    for (call, answered) in [
        (row_by_hand(RecordDeals(true)), None),
        (theme, Some("refused".to_owned())),
    ] {
        let mut window = Window::default();
        assert_eq!(settings_call(&mut window, call.clone()), None, "it ran");
        assert!(window.toasts.is_empty());
        assert_eq!(settings_call(&mut window, call), answered);
        assert_eq!(window.toasts, ["refused"]);
    }
}
