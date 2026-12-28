//! Throwaway: a breakage switched on by name on this thread, for a check of tests.

use std::cell::Cell;

thread_local!(static NOW: Cell<&'static str> = const { Cell::new("") });

pub fn set(name: &'static str) {
    NOW.set(name);
}

#[must_use]
pub fn is(name: &str) -> bool {
    NOW.get() == name
}
