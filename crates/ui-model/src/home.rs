//! Home page actions. Market identity and navigation stay with workspace/chrome.

#[derive(Default, Debug, PartialEq, Eq)]
pub struct State;

pub enum Intent {
    OpenMarket,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effects {
    OpenMarket,
}

pub struct Model;

impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;

    fn update(_: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::OpenMarket => Effects::OpenMarket,
        }
    }
}

#[cfg(test)]
#[path = "home_tests.rs"]
mod home_tests;
