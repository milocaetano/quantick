//! Implements a `State` that neither this file nor an ancestor declares.
use crate::left::State;

impl State {
    fn shared(&self) {}
}
