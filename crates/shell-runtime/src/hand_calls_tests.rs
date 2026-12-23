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
