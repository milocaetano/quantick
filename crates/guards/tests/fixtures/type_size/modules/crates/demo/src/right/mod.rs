//! Another private `State`, unrelated to `left`'s, declared in a `mod.rs`.
mod deep;

struct State;

impl State {
    fn idle(&self) {}
}
