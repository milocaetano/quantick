//! Which window Esc closes: the top one, and only it.
//!
//! Every window or popup that closes on Esc claims it on each pass it is
//! shown; the frontmost of the live claims takes the key. The host forwards
//! the pass it is on, its windows back to front, and whether a dropdown
//! stands open over them.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct EscapeStack {
    claims: BTreeMap<u64, Claim>,
}

#[derive(Debug, Clone, Copy)]
struct Claim {
    pass: u64,
    covered: bool,
}

impl Claim {
    /// Shown on `pass` or the one before it: a window painted later in this
    /// pass has not claimed yet.
    fn live(self, pass: u64) -> bool {
        self.pass + 1 >= pass
    }
}

impl EscapeStack {
    /// Note that `window` closes on Esc and is shown on `pass`, and answer
    /// whether Esc is its own: no dropdown `covered` it on this pass or the
    /// last, and no live claim stands in front of it in `back_to_front`. A
    /// window not listed there yet is new, so it is in front.
    pub fn claim(&mut self, window: u64, pass: u64, covered: bool, back_to_front: &[u64]) -> bool {
        self.claims.retain(|_, claim| claim.live(pass));
        let was = self.claims.get(&window).is_some_and(|claim| claim.covered);
        self.claims.insert(window, Claim { pass, covered });
        let depth = |window: &u64| {
            let at = back_to_front.iter().position(|shown| shown == window);
            at.unwrap_or(usize::MAX)
        };
        !was && !covered && self.claims.keys().copied().max_by_key(depth) == Some(window)
    }

    /// Whether some window on screen on `pass` would close on Esc.
    #[must_use]
    pub fn held(&self, pass: u64) -> bool {
        self.claims.values().any(|claim| claim.live(pass))
    }
}

#[cfg(test)]
#[path = "dismiss_tests.rs"]
mod tests;
