//! The one place this crate may panic on a branch an earlier step rules out.

/// A branch an earlier step rules out, naming that step.
#[expect(
    clippy::panic,
    reason = "the caller names the invariant that rules this branch out"
)]
pub(crate) fn broken(why: &str) -> ! {
    panic!("{why}")
}
