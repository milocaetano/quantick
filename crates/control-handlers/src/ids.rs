//! Construction of identifiers that are compile-time constants.

use quantick_control::id::IdValidationError;
use quantick_control_host::projection::ProjectionRegistryError;

/// Turns a rejected constant identifier into a registry refusal, so
/// registration reports it instead of panicking.
pub(crate) fn registry_id<T>(
    id: Result<T, IdValidationError>,
) -> Result<T, ProjectionRegistryError> {
    id.map_err(|error| ProjectionRegistryError::InvalidDescriptor(error.to_string()))
}

/// Unwraps an identifier built from a constant that a unit test pins as valid.
#[allow(
    clippy::expect_used,
    reason = "constant identifiers are pinned valid by tests"
)]
#[track_caller]
pub(crate) fn static_id<T>(id: Result<T, IdValidationError>) -> T {
    id.expect("constant identifier is valid")
}

/// A value the surrounding code has just established, or a constant a unit
/// test pins: absence is a bug, reported loudly with `what`.
pub(crate) trait Invariant<T> {
    fn invariant(self, what: &str) -> T;
}

impl<T, E: std::fmt::Debug> Invariant<T> for Result<T, E> {
    #[allow(
        clippy::expect_used,
        reason = "the one place a held invariant is asserted"
    )]
    #[track_caller]
    fn invariant(self, what: &str) -> T {
        self.expect(what)
    }
}

impl<T> Invariant<T> for Option<T> {
    #[allow(
        clippy::expect_used,
        reason = "the one place a held invariant is asserted"
    )]
    #[track_caller]
    fn invariant(self, what: &str) -> T {
        self.expect(what)
    }
}
