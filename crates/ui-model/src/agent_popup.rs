//! Assistant notification presentation state; notification policy stays in control-handlers' wire module.
use quantick_control_wire::notify::AgentPopup;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct State {
    pending: Option<AgentPopup>,
}
impl State {
    pub fn pending(&self) -> Option<&AgentPopup> {
        self.pending.as_ref()
    }
}

#[derive(Debug)]
pub enum Intent {
    Show(AgentPopup),
    Dismiss,
    WindowClosed,
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = ();
    fn update(state: &mut State, intent: Intent) {
        match intent {
            Intent::Show(popup) => state.pending = Some(popup),
            Intent::Dismiss | Intent::WindowClosed => state.pending = None,
        }
    }
}

#[cfg(test)]
#[path = "agent_popup_tests.rs"]
mod agent_popup_tests;
