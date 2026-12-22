//! Held invariants: the one audited place an established value fails loudly.
//! The wire shapes and the handlers share it.

/// A value the surrounding code has just established: absence is a bug,
/// reported loudly with `what`.
pub trait Invariant<T> {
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
