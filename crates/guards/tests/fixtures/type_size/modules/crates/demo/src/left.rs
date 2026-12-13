//! A private `State` of its own, implemented here and in a child module.
mod child;

struct State {
    count: u32,
}

impl State {
    fn new() -> Self {
        Self { count: 0 }
    }
}
