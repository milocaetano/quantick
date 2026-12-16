//! The one place this crate may panic: an internal invariant that cannot fail.
//!
//! Each call names the invariant it relies on. Anything that can fail on input
//! or on the trader's saved data returns a typed error instead and never comes
//! here.

use std::fmt::Debug;

/// Unwraps a value an earlier step guarantees is present, naming that step.
pub(crate) trait Invariant<T> {
    /// The value, or a panic saying which invariant was broken.
    fn invariant(self, why: &str) -> T;
}

impl<T> Invariant<T> for Option<T> {
    #[expect(
        clippy::expect_used,
        reason = "the caller names the invariant that makes this `Some`"
    )]
    fn invariant(self, why: &str) -> T {
        self.expect(why)
    }
}

impl<T, E: Debug> Invariant<T> for Result<T, E> {
    #[expect(
        clippy::expect_used,
        reason = "the caller names the invariant that makes this `Ok`"
    )]
    fn invariant(self, why: &str) -> T {
        self.expect(why)
    }
}

/// A branch an earlier step rules out, naming that step.
#[expect(
    clippy::panic,
    reason = "the caller names the invariant that rules this branch out"
)]
pub(crate) fn broken(why: &str) -> ! {
    panic!("{why}")
}
