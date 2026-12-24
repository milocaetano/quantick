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
