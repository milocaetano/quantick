//! Selection of the watermark target; the host owns preview authority and geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    None,
    Preview,
    Focused,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct State {
    pub forced: bool,
    pub preview_available: bool,
    pub focused_available: bool,
    pub target: Target,
}

pub enum Intent {
    Force(bool),
    Refresh {
        preview_available: bool,
        focused_available: bool,
    },
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = ();

    fn update(state: &mut State, intent: Intent) {
        match intent {
            Intent::Force(forced) => state.forced = forced,
            Intent::Refresh {
                preview_available,
                focused_available,
            } => {
                state.preview_available = preview_available;
                state.focused_available = focused_available;
            }
        }
        state.target = if state.preview_available {
            Target::Preview
        } else if state.forced && state.focused_available {
            Target::Focused
        } else {
            Target::None
        };
    }
}

#[cfg(test)]
#[path = "indicator_preview_tests.rs"]
mod indicator_preview_tests;
