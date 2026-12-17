//! Held invariants for the wire shapes, which may not reach the handler
//! modules: the same two helpers `crate::ids` gives the handlers.

use quantick_control::id::IdValidationError;

/// Unwraps an identifier built from a constant that a unit test pins as valid.
#[allow(
    clippy::expect_used,
    reason = "a literal id in the source; a unit test builds every one, so an invalid one fails the build's tests"
)]
#[track_caller]
pub(crate) fn static_id<T>(id: Result<T, IdValidationError>) -> T {
    id.expect("constant identifier is valid")
}

/// A value the surrounding code has just established: absence is a bug,
/// reported loudly with `what`.
pub(crate) trait Invariant<T> {
    fn invariant(self, what: &str) -> T;
}

impl<T, E: std::fmt::Debug> Invariant<T> for Result<T, E> {
    #[allow(
        clippy::expect_used,
        reason = "the one audited place a held invariant fails loudly; each caller names it in `what`"
    )]
    #[track_caller]
    fn invariant(self, what: &str) -> T {
        self.expect(what)
    }
}

impl<T> Invariant<T> for Option<T> {
    #[allow(
        clippy::expect_used,
        reason = "the one audited place a held invariant fails loudly; each caller names it in `what`"
    )]
    #[track_caller]
    fn invariant(self, what: &str) -> T {
        self.expect(what)
    }
}
